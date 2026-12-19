use std::process::Command;

const KEY: &str = "EvLkWuR2Ko7zj8t5QYHUDrwhsUtxedU54w4La6UqfxNz";

fn output(args: &[&str]) -> String {
    let manifest = r#"{
        "name":"meter","version":"1","description":"","layouts":[],"events":[],"policies":[],
        "instructions":[{"name":"increment","tag":1,"discriminatorBytes":[1],"args":[],
          "accounts":[{"name":"authority","signer":true,"writable":false},
                      {"name":"record","signer":false,"writable":false,"address":"KEY"}]}]
    }"#
    .replace("KEY", KEY);
    let result = Command::new(env!("CARGO_BIN_EXE_hopper"))
        .args(args)
        .arg(manifest)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn both_generation_commands_place_the_revision_record() {
    for (lang, target) in [
        ("--ts", "ts"),
        ("--kit", "kit"),
        ("--rust", "rust-client"),
        ("--kt", "kt"),
        ("--py", "py"),
        ("--go", "go"),
        ("--c", "c"),
    ] {
        let generated = output(&["client", "gen", lang]);
        assert!(generated.contains(KEY), "{lang}");
        assert_eq!(
            generated.trim_end(),
            output(&["compile", "--emit", target]).trim_end(),
            "{lang}"
        );
    }
}
