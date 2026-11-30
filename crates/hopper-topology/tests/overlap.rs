use serde_json::{json, Value};
use solana_pubkey::Pubkey;
use std::io::Write;
use std::process::{Command, Stdio};

fn key(byte: u8) -> String {
    Pubkey::new_from_array([byte; 32]).to_string()
}

fn response(keys: Value) -> Value {
    json!({"jsonrpc":"2.0", "id":1, "result":{"transaction":{"message":{"accountKeys":keys}}}})
}

#[test]
fn overlap_explains_payer_and_loaded_keys_and_refuses_unresolved_messages() {
    let payer = json!({"pubkey":key(1),"signer":true,"writable":true,"source":"transaction"});
    let readonly = json!({"pubkey":key(2),"signer":false,"writable":false,"source":"transaction"});
    let lookup = json!({"pubkey":key(3),"signer":false,"writable":true,"source":"lookupTable"});
    let left = response(json!([payer, readonly, lookup]));
    let path = std::env::temp_dir().join(format!("hopper-overlap-{}.json", std::process::id()));
    std::fs::write(&path, left.to_string()).unwrap();
    let compare = |right: Value| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_hopper-topology"))
            .arg("overlap")
            .arg(&path)
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(right.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let mut read_lookup = lookup.clone();
    read_lookup["writable"] = json!(false);
    let output = compare(response(json!([payer, readonly, read_lookup])));
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!([
            {"pubkey":key(1),"leftWritable":true,"rightWritable":true,"leftFeePayer":true,"rightFeePayer":true},
            {"pubkey":key(3),"leftWritable":true,"rightWritable":false,"leftFeePayer":false,"rightFeePayer":false}
        ])
    );
    for bad in [
        response(json!([key(1)])),
        response(json!([payer, payer])),
        response(json!([readonly])),
        response(json!([])),
        json!({"result":null}),
    ] {
        assert!(!compare(bad).status.success());
    }
    std::fs::remove_file(path).unwrap();
}
