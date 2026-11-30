use serde_json::{json, Value};

fn builders(sites: &Value) -> Vec<&str> {
    sites
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["builder"].as_str().unwrap())
        .collect()
}

fn unknown<'a>(handler: &'a Value, expression: &str) -> Option<&'a Value> {
    handler["unknowns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["expression"] == expression)
}

#[test]
fn every_token_call_is_reported_and_helpers_stay_opaque() {
    let report: Value =
        serde_json::from_str(crate::escrow_program::__HOPPER_SOURCE_CALLS_JSON).unwrap();
    let handlers = report["handlers"].as_array().unwrap();
    assert_eq!(handlers.len(), 3);
    let (make, take, cancel) = (&handlers[0], &handlers[1], &handlers[2]);

    assert_eq!(
        builders(&make["sites"]),
        ["CreateAccount", "InitializeAccount3", "TransferChecked"]
    );
    assert_eq!(
        builders(&take["sites"]),
        [
            "TransferChecked",
            "TransferChecked",
            "TransferChecked",
            "CloseAccount"
        ]
    );
    assert_eq!(
        builders(&cancel["sites"]),
        ["TransferChecked", "CloseAccount"]
    );

    let payment: Vec<_> = take["sites"][0]["roles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["source"].as_str().unwrap(),
                r["writable"].as_bool().unwrap(),
                r["signer"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        payment,
        [
            ("taker_source", true, false),
            ("mint_b", false, false),
            ("maker_receive", true, false),
            ("taker", false, true)
        ]
    );

    let refund = &take["sites"][2];
    assert_eq!(
        refund["guards"],
        json!([{"condition":"balance > amount_offered","branch":"then"}])
    );
    assert_eq!(refund["operands"]["amount"], "balance - amount_offered");

    let release = &take["sites"][1]["signer"];
    assert_eq!(release["argument"], "& signers");
    let bindings = release["bindings"].as_array().unwrap();
    for name in ["bump", "seeds", "signers"] {
        assert!(bindings.iter().any(|b| b["name"] == name), "{name}");
    }

    assert_eq!(
        unknown(take, "token_balance").unwrap()["reason"],
        "callee body unavailable or ambiguous"
    );
    assert!(unknown(make, "init_escrow_with").is_some());
    let vault_init = &make["sites"][1];
    assert_eq!(vault_init["roles"].as_array().unwrap().len(), 2);
    assert!(vault_init["operands"].get("owner").is_some());
}
