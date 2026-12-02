fn legacy_surface_terms() -> Vec<String> {
    vec![
        ["#", "[hopper", "::context]"].concat(),
        ["#", "[signer]"].concat(),
        ["ctx: ", "Context<"].concat(),
        ["Account", "View"].concat(),
        "program_dispatch!".to_string(),
        ["_load", "_mut("].concat(),
        ["_load", "("].concat(),
    ]
}

/// The text outside fenced blocks whose info string names `anchor`. Those
/// quote another framework's program for comparison, in that framework's
/// own spelling, and are not Hopper's surface.
fn without_quoted_anchor(contents: &str) -> String {
    let mut out = String::with_capacity(contents.len());
    let mut quoting = false;
    for line in contents.lines() {
        let fence = line.trim_start().starts_with("```");
        if quoting {
            quoting = !fence;
            continue;
        }
        if fence && line.contains("anchor") {
            quoting = true;
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

#[test]
fn quoted_anchor_blocks_are_the_only_exemption() {
    let doc =
        "intro ctx: Context<A>\n```rust anchor\nctx: Context<B>\n```\nafter\n```rust\nkept\n```\n";
    let kept = without_quoted_anchor(doc);
    assert!(kept.contains("ctx: Context<A>"));
    assert!(!kept.contains("Context<B>"));
    assert!(kept.contains("after") && kept.contains("kept"));
}

#[test]
fn public_docs_and_templates_stay_on_first_touch_surface() {
    let files = [
        ("README.md", include_str!("../README.md")),
        (
            "docs/FIRST_FIVE_MINUTES.md",
            include_str!("../docs/FIRST_FIVE_MINUTES.md"),
        ),
        (
            "docs/GETTING_STARTED_SERIOUS.md",
            include_str!("../docs/GETTING_STARTED_SERIOUS.md"),
        ),
        (
            "docs/WRITING_HOPPER_PROGRAMS.md",
            include_str!("../docs/WRITING_HOPPER_PROGRAMS.md"),
        ),
        (
            "docs/PROGRAM_MIGRATION.md",
            include_str!("../docs/PROGRAM_MIGRATION.md"),
        ),
        (
            "docs/BOUNDED_MULTISIG.md",
            include_str!("../docs/BOUNDED_MULTISIG.md"),
        ),
        (
            "docs/DYNAMIC_TAILS.md",
            include_str!("../docs/DYNAMIC_TAILS.md"),
        ),
        ("docs/WHY_HOPPER.md", include_str!("../docs/WHY_HOPPER.md")),
        (
            "docs/TOKEN_2022_GUIDE.md",
            include_str!("../docs/TOKEN_2022_GUIDE.md"),
        ),
        (
            "tools/hopper-cli/src/cmd/add.rs",
            include_str!("../tools/hopper-cli/src/cmd/add.rs"),
        ),
        (
            "examples/hopper-counter/src/lib.rs",
            include_str!("../examples/hopper-counter/src/lib.rs"),
        ),
        (
            "examples/hopper-vault/src/lib.rs",
            include_str!("../examples/hopper-vault/src/lib.rs"),
        ),
        (
            "examples/hopper-escrow/src/lib.rs",
            include_str!("../examples/hopper-escrow/src/lib.rs"),
        ),
    ];

    let terms = legacy_surface_terms();
    let mut violations = Vec::new();

    for (path, contents) in files {
        let contents = without_quoted_anchor(contents);
        for term in &terms {
            if contents.contains(term) {
                violations.push(format!("{path} contains {term:?}"));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "public docs/templates should lead with Ctx<T>, ctx.accounts.*, and typed wrappers:\n{}",
        violations.join("\n")
    );
}
