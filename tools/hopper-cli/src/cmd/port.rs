//! Start a replacement crate from the interface its clients already use.
use super::lifecycle::{render_cargo_toml, render_hopper_dependency, Template};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

const USAGE: &str = "hopper port --idl <anchor.json> --out <new-directory> [--crate <anchor-directory>] [--local-hopper <directory>]";

fn identifier(value: &Value) -> Result<String, String> {
    let name = value["name"]
        .as_str()
        .ok_or("IDL entry is missing a name")?;
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(format!("invalid Rust name in the IDL: {name:?}"));
    }
    // Match the selector importer's normalization, including consecutive capitals.
    let mut snake = String::new();
    for (i, c) in name.chars().enumerate() {
        if i > 0 && c.is_ascii_uppercase() {
            snake.push('_');
        }
        snake.push(c.to_ascii_lowercase());
    }
    syn::parse_str::<syn::Ident>(&snake)
        .map_err(|_| format!("unsupported Rust identifier {name:?}"))?;
    Ok(snake)
}

fn account_fields(
    accounts: &[Value],
    prefix: &str,
    used: &mut BTreeSet<String>,
    fields: &mut String,
) -> Result<(), String> {
    for account in accounts {
        let name = format!("{prefix}{}", identifier(account)?);
        if let Some(group) = account.get("accounts") {
            account_fields(
                group.as_array().ok_or("expected an account group")?,
                &format!("{name}_"),
                used,
                fields,
            )?;
            continue;
        }
        if !used.insert(name.clone()) {
            return Err(format!("duplicate account field {name}"));
        }
        let flag = |modern: &str, legacy: &str| -> Result<bool, String> {
            account
                .get(modern)
                .or_else(|| account.get(legacy))
                .map(|v| {
                    v.as_bool()
                        .ok_or_else(|| format!("{name}.{modern} must be a boolean"))
                })
                .unwrap_or(Ok(false))
        };
        let ty = if flag("signer", "isSigner")? {
            "Signer<'info>"
        } else {
            "UncheckedAccount<'info>"
        };
        if flag("writable", "isMut")? {
            fields.push_str("    #[account(mut)]\n");
        }
        if flag("optional", "isOptional")? {
            writeln!(fields, "    pub {name}: Option<{ty}>,").unwrap();
        } else {
            writeln!(fields, "    pub {name}: {ty},").unwrap();
        }
    }
    Ok(())
}

fn source_handlers(root: &Path) -> Result<BTreeSet<String>, String> {
    let source = root.join("src/lib.rs");
    let body = fs::read_to_string(&source).map_err(|e| format!("{}: {e}", source.display()))?;
    let file = syn::parse_file(&body).map_err(|e| e.to_string())?;
    for item in file.items {
        if let syn::Item::Mod(module) = item {
            if module.attrs.iter().any(|a| {
                a.path()
                    .segments
                    .last()
                    .is_some_and(|s| s.ident == "program")
            }) {
                let (_, items) = module
                    .content
                    .ok_or("expected an inline Anchor program module")?;
                return Ok(items
                    .iter()
                    .filter_map(|item| match item {
                        syn::Item::Fn(f) if matches!(f.vis, syn::Visibility::Public(_)) => {
                            Some(f.sig.ident.to_string())
                        }
                        _ => None,
                    })
                    .collect());
            }
        }
    }
    Err(format!("no Anchor program module in {}", source.display()))
}

fn generate(args: &[String]) -> Result<usize, String> {
    let mut opts = BTreeMap::new();
    for pair in args.chunks(2) {
        if pair.len() != 2
            || !matches!(
                pair[0].as_str(),
                "--idl" | "--out" | "--crate" | "--local-hopper"
            )
            || opts.insert(pair[0].as_str(), Path::new(&pair[1])).is_some()
        {
            return Err(USAGE.into());
        }
    }
    let idl = *opts.get("--idl").ok_or(USAGE)?;
    let out = *opts.get("--out").ok_or(USAGE)?;
    let bytes = fs::read(idl).map_err(|e| format!("{}: {e}", idl.display()))?;
    let doc: Value = serde_json::from_slice(&bytes).map_err(|e| format!("invalid IDL: {e}"))?;
    let instructions = doc["instructions"]
        .as_array()
        .filter(|v| !v.is_empty())
        .ok_or("expected at least one IDL instruction")?;
    let original = opts
        .get("--crate")
        .map(|path| source_handlers(path))
        .transpose()?;
    let mut source = String::from("#![cfg_attr(target_os = \"solana\", no_std)]\n\nuse hopper::prelude::*;\nhopper::nostd_runtime!();\nhopper::declare_program!(original, \"idl/original.json\");\n\n");
    let mut handlers = String::from("#[program(discriminators = \"idl/original.json\", require_all_instructions, unknown_discriminator_error = 101)]\nmod replacement {\n    use super::*;\n");
    let mut names = BTreeSet::new();
    let mut context_names = BTreeSet::new();
    for ix in instructions {
        let name = identifier(ix)?;
        if !names.insert(name.clone()) {
            return Err(format!("duplicate instruction {name}"));
        }
        if original.as_ref().is_some_and(|set| !set.contains(&name)) {
            return Err(format!(
                "IDL handler {name} is missing from the supplied Anchor crate"
            ));
        }
        let mut fields = String::new();
        account_fields(
            ix["accounts"]
                .as_array()
                .ok_or("expected an instruction account list")?,
            "",
            &mut BTreeSet::new(),
            &mut fields,
        )?;
        let mut context = "&mut Context<'_>".to_owned();
        if !fields.is_empty() {
            let ty = format!(
                "{}Accounts",
                name.split('_')
                    .filter(|s| !s.is_empty())
                    .map(|s| s[..1].to_uppercase() + &s[1..])
                    .collect::<String>()
            );
            if !context_names.insert(ty.clone()) {
                return Err(format!("duplicate generated context {ty}"));
            }
            writeln!(
                source,
                "#[derive(Accounts)]\npub struct {ty}<'info> {{\n{fields}}}\n"
            )
            .unwrap();
            context = format!("Ctx<{ty}>");
        }
        writeln!(handlers, "\n    #[instruction]\n    pub fn {name}(_ctx: {context}) -> ProgramResult {{\n        Err(ProgramError::InvalidInstructionData)\n    }}").unwrap();
    }
    source.push_str(&handlers);
    source.push_str("}\n");
    let mut errors = BTreeSet::new();
    if let Some(entries) = doc.get("errors") {
        source.push_str("\n#[allow(dead_code)]\npub mod original_errors {\n");
        for entry in entries.as_array().ok_or("expected an error list")? {
            let name = identifier(entry)?.to_ascii_uppercase();
            let code = entry["code"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or("expected a u32 error code")?;
            if !errors.insert(name.clone()) {
                return Err(format!("duplicate error {name}"));
            }
            writeln!(source, "    pub const {name}: u32 = {code};").unwrap();
        }
        source.push_str("}\n");
    }
    let local = opts
        .get("--local-hopper")
        .map(|p| std::path::absolute(p).map_err(|e| e.to_string()))
        .transpose()?;
    let path = local
        .as_ref()
        .map(|p| p.to_str().ok_or("invalid local Hopper path"))
        .transpose()?;
    if path.is_some_and(|s| s.contains(['"', '\n', '\r'])) {
        return Err("invalid local Hopper path".into());
    }
    let dependency = render_hopper_dependency(path, Template::Minimal);
    let cargo = render_cargo_toml("hopper-replacement", &dependency) + "\n[workspace]\n";
    let write = || -> std::io::Result<()> {
        if out.try_exists()? {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "port destination already exists",
            ));
        }
        let parent = out
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut stage = crate::sdk_dir::Staging::new(parent, out)?;
        fs::create_dir(stage.path().join("idl"))?;
        fs::create_dir(stage.path().join("src"))?;
        fs::write(stage.path().join("idl/original.json"), bytes)?;
        fs::write(stage.path().join("src/lib.rs"), source)?;
        fs::write(stage.path().join("Cargo.toml"), cargo)?;
        stage.publish(out)
    };
    write().map_err(|e| format!("create {}: {e}", out.display()))?;
    Ok(instructions.len())
}

pub fn cmd_port(args: &[String]) {
    if args == ["--help"] {
        println!("{USAGE}");
        return;
    }
    match generate(args) {
        Ok(n) => println!("Created {n} handler stubs. Implement the original constraints, argument and return encodings, business rules and errors before upgrading."),
        Err(e) => { eprintln!("{e}"); std::process::exit(1); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn port_keeps_the_original_interface_and_refuses_to_overwrite() {
        let root = crate::sdk_dir::Staging::new(&std::env::temp_dir(), Path::new("")).unwrap();
        let idl = root.path().join("bridge.json");
        let output = root.path().join("replacement");
        let doc = json!({"metadata":{"spec":"0.1.0"}, "instructions":[{
            "name":"settleFee","discriminator":[23, 91],"accounts":[
                {"name":"book","accounts":[{"name":"payer","writable":true,"signer":true}]},
                {"name":"tip","optional":true}],"args":[]
        }],"errors":[{"name":"FeeTooHigh","code":6084}]});
        let json = serde_json::to_string_pretty(&doc).unwrap();
        fs::write(&idl, &json).unwrap();
        let args = vec![
            "--idl".into(),
            idl.display().to_string(),
            "--out".into(),
            output.display().to_string(),
        ];
        assert_eq!(generate(&args).unwrap(), 1);
        assert_eq!(
            fs::read_to_string(output.join("idl/original.json")).unwrap(),
            json
        );
        let code = fs::read_to_string(output.join("src/lib.rs")).unwrap();
        syn::parse_file(&code).unwrap();
        for item in [
            "pub fn settle_fee",
            "#[account(mut)]\n    pub book_payer: Signer",
            "pub tip: Option<UncheckedAccount",
            "FEE_TOO_HIGH: u32 = 6084",
            "Err(ProgramError::InvalidInstructionData)",
        ] {
            assert!(code.contains(item), "{item}");
        }
        assert!(generate(&args).unwrap_err().contains("already exists"));
        assert_eq!(fs::read_to_string(output.join("src/lib.rs")).unwrap(), code);
    }
}
