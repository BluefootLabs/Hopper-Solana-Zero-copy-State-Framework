use serde_json::json;
use std::process::Command;

#[test]
fn validate_uses_the_deployed_layout_even_after_it_leaves_the_program() {
    let order = json!({
        "name": "Order", "layoutId": "0102030405060708", "disc": 93,
        "version": 1, "totalSize": 9, "headerLen": 0, "finalTag": 129,
        "fields": [
            {"name": "amount", "offset": 0, "size": 8, "type": "WireU64"},
            {"name": "tag", "offset": 8, "size": 1, "type": "u8"}
        ]
    });
    let mut quote = order.clone();
    quote["name"] = json!("Quote");
    quote["layoutId"] = json!("4102030405060708");
    let live = json!({"name": "book", "layouts": [order]}).to_string();
    let candidate = json!({"name": "book", "layouts": [quote]}).to_string();
    let validate = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_hopper"))
            .args(["schema", "validate"])
            .args(args)
            .output()
            .unwrap()
    };
    assert!(validate(&[&candidate]).status.success());
    assert!(validate(&[&live, "--against", &live]).status.success());
    let refused = validate(&[&candidate, "--against", &live]);
    assert_eq!(refused.status.code(), Some(1));
    let reason = String::from_utf8(refused.stdout).unwrap();
    for detail in ["Order", "Quote", "0102030405060708", "4102030405060708"] {
        assert!(reason.contains(detail), "{reason}");
    }
    let missing = validate(&[&candidate, "--against"]);
    assert_eq!(missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("Usage"));
}

#[test]
fn manager_distinguishes_stored_headers_from_account_fields() {
    let manifest = json!({"name": "book", "layouts": [
        {"name": "Bid", "layoutId": "0102030405060708", "disc": 93, "version": 1,
            "totalSize": 18, "headerLen": 0, "finalTag": 129,
            "fields": [
                {"name": "price", "offset": 0, "size": 8, "type": "WireU64"},
                {"name": "seq", "offset": 8, "size": 8, "type": "WireU64", "intent":"pda_seed"},
                {"name": "bump", "offset": 16, "size": 1, "type": "u8", "intent":"bump"},
                {"name": "tag", "offset": 17, "size": 1, "type": "u8", "intent":"hash"}
            ]},
        {"name": "Count", "layoutId": "aabbccddeeff0011", "disc": 2, "version": 1,
            "totalSize": 17, "fields": [
                {"name": "count", "offset": 9, "size": 8, "type": "WireU64"}
            ]}
    ]})
    .to_string();
    let run = |action: &str, data: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_hopper"))
            .args(["manager", action, &manifest, data])
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap() + &String::from_utf8(out.stderr).unwrap(),
        )
    };
    let bid = |suffix: &str| format!("1234567890abcdef0000000000000000{suffix}");
    let (status, text) = run("identify", &bid("fe81"));
    assert_eq!(status, Some(0), "{text}");
    assert!(text.contains("MATCH: Bid v1"), "{text}");
    assert!(
        !text.contains("Header disc") && !text.contains("Layout ID"),
        "{text}"
    );
    let (_, text) = run("identify", &bid("0081"));
    assert!(
        text.contains("NO MATCH") && text.contains("signing bump is zero"),
        "{text}"
    );
    let (status, text) = run("decode", &bid("0081"));
    assert_eq!(status, Some(1));
    assert!(
        text.contains("signing bump is zero") && !text.contains("layout_id="),
        "{text}"
    );
    let (_, text) = run("decode", &bid("0082"));
    assert!(!text.contains("signing bump is zero"), "{text}");
    let (status, text) = run("identify", "4aaabbccddeeff00110000000000000000");
    assert_eq!(status, Some(0));
    assert!(
        text.contains("MATCH: Count v1")
            && text.contains("Header disc  : 2")
            && text.contains("Layout ID    : aabbccddeeff0011"),
        "{text}"
    );
}
