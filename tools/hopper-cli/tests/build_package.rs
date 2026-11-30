use std::process::Command;

#[test]
fn invalid_sbf_package_selection_fails_the_command() {
    for (args, diagnostic) in [
        (vec!["build", "-p"], "requires a package name"),
        (
            vec!["build", "-p", "no-such-hopper-fixture-package"],
            "Could not find a workspace member named no-such-hopper-fixture-package",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_hopper"))
            .args(args)
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains(diagnostic));
    }
}
