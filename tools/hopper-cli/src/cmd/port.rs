//! Start a replacement crate from the interface its clients already use.
mod manifest;
mod source;
mod translate;

use super::lifecycle::{render_cargo_toml, render_hopper_dependency, Template};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

const USAGE: &str = "hopper port --idl <anchor.json> --out <new-directory> [--crate <anchor-directory>] [--local-hopper <directory>] [--pda-bumps canonical]\nhopper port --source <program-crate-directory> --out <new-directory> [--local-hopper <directory>]\n\n--idl keeps a deployed program's interface and leaves each handler to write.\n--source rewrites an Anchor, Quasar or Pinocchio program's crate as a Hopper\nprogram and lists what it left for you in PORTING.md.";

/// The porting notes: what changed for every port, then what this one
/// left for the author.
fn porting(
    root: &Path,
    translated: &translate::Translation,
    original: &manifest::Original,
) -> String {
    if let Some(views) = translated.pinocchio {
        return porting_pinocchio(root, translated, original, views);
    }
    let mut text = format!(
        "# Porting notes\n\n`hopper port --source` wrote this crate from the program in\n\n    {}\n\nThe state, the account contexts and the handlers were carried over, each\nrewritten to its Hopper form.\n\nThis is a new program, not an upgrade of the old one:\n\n",
        root.display().to_string().replace('\\', "/")
    );
    text.push_str("- Instructions. A handler keeps the number its original wrote. The others\n  take one byte each, in the order they were declared. Rebuild clients from\n  this program's manifest.\n");
    text.push_str("- Accounts. A Hopper account starts with a 16-byte header, so accounts the\n  original created on chain do not load here. A program with accounts on\n  chain keeps its interface with `hopper port --idl`.\n");
    text.push_str("- Errors. Custom errors keep their numbers. Hopper's own checks refuse with\n  Hopper's codes: a failed `has_one` or `address` is `InvalidAccountData`,\n  failed seeds are `InvalidSeeds`, and a `constraint` with no error of its\n  own is `Custom(0xC000 + n)`, n the field's place in the context counted\n  from 0, one code for every such constraint on the field.\n");
    overflow(original, &mut text);
    if translated.required != 0 {
        text.push_str("\n## Checks required before the first build\n\nEach entry marked **Build blocked** has a matching `compile_error!` in the generated source. Restore that check, test the refusal, then remove its diagnostic.\n\n");
    }
    text.push_str("- Not carried over: tests and `[dev-dependencies]`. Comments stay beside\n  the code they were on; a comment on code the port rewrote sits where the\n  rewrite begins, so read it again there.\n\n");
    let notes: Vec<&String> = original.notes.iter().chain(&translated.notes).collect();
    if notes.is_empty() {
        text.push_str("Nothing else was left for you. Build it, port the tests and run them.\n");
    } else {
        text.push_str("Left for you, by where it is:\n\n");
        for note in notes {
            text.push_str(note);
            text.push('\n');
        }
    }
    text
}

/// The overflow line both kinds of port write.
fn overflow(original: &manifest::Original, text: &mut String) {
    if original.overflow_checks {
        let _ = writeln!(
            text,
            "- Overflow. The original checked arithmetic overflow in release builds\n  ({}), and so does this program.",
            original.overflow_from
        );
    } else {
        let _ = writeln!(
            text,
            "- Overflow. The original did not check arithmetic overflow in release\n  builds ({}), so this program does not either. Set\n  `overflow-checks = true` under `[profile.release]` to check it.",
            original.overflow_from
        );
    }
}

/// The porting notes for a Pinocchio program, which keeps its interface.
fn porting_pinocchio(
    root: &Path,
    translated: &translate::Translation,
    original: &manifest::Original,
    views: translate::Views,
) -> String {
    let mut text = format!(
        "# Porting notes\n\n`hopper port --source` wrote this crate from the Pinocchio program in\n\n    {}\n\nIt is the same program on Hopper's raw layer. Each Pinocchio name became\nits Hopper name: the entrypoint, the account views, the derivation\nfunctions, the CPI builders, the sysvars.\n\n",
        root.display().to_string().replace('\\', "/")
    );
    text.push_str("- Interface. The instruction data, the account bytes and the program's\n  own error codes are the original's. Deployed as an upgrade, at the same\n  address, it keeps the original's clients and accounts. At a new address\n  it has neither: those accounts belong to the old program and their\n  addresses derive from its id. Where a call refuses with another code\n  than Pinocchio's, a note below says so.\n");
    text.push_str(match views {
        translate::Views::Info => "- Accounts. A handler takes `&[AccountView]` where Pinocchio took\n  `&[AccountInfo]`: the same views, under Hopper's name. An address is an\n  `Address`, where Pinocchio wrote one as its bytes, `[u8; 32]`. The port\n  converts between the two where the program mixed them.\n",
        translate::Views::Shared => "- Accounts. A handler takes `&[AccountView]`, as the original's did:\n  every change to an account goes through a method that takes `&self`.\n",
        translate::Views::Exclusive => "- Accounts. A handler takes `&[AccountView]` where Pinocchio took\n  `&mut [AccountView]`: every change to an account goes through a method\n  that takes `&self`.\n",
    });
    overflow(original, &mut text);
    text.push_str("- Not carried over: tests and `[dev-dependencies]`. Comments stay beside\n  the code they were on.\n\n");
    text.push_str("From here, docs/FROM_PINOCCHIO.md moves the program onto typed accounts,\nthe one-hash address check and the framework's generated checks, one step\nat a time.\n\n");
    let notes: Vec<&String> = original.notes.iter().chain(&translated.notes).collect();
    if notes.is_empty() {
        text.push_str("Nothing else was left for you. Build it, port the tests and run them.\n");
    } else {
        text.push_str("Left for you, by where it is:\n\n");
        for note in notes {
            text.push_str(note);
            text.push('\n');
        }
    }
    text
}

/// The port's manifest: Hopper's release profile, with the original's
/// name, version, edition, what its package says about itself, other
/// dependencies, features and overflow setting. The scaffold's own license,
/// description and `publish` are the template's, not the program's, so
/// they go: the port says what the original said, and nothing it did not.
fn port_manifest(original: &manifest::Original, dependency: &str) -> Result<String, String> {
    let mut cargo = render_cargo_toml(&original.name, dependency);
    let replace = |cargo: &mut String, from: &str, to: &str| -> Result<(), String> {
        if !cargo.contains(from) {
            return Err(format!("the Cargo.toml template has no `{}`", from.trim()));
        }
        *cargo = cargo.replacen(from, to, 1);
        Ok(())
    };
    let mut package = format!(
        "version = {}\nedition = \"{}\"\n",
        original.version, original.edition
    );
    for line in &original.package {
        package.push_str(line);
        package.push('\n');
    }
    replace(
        &mut cargo,
        "version = \"0.1.0\"\nedition = \"2021\"\nlicense = \"Apache-2.0\"\npublish = false\ndescription = \"Hopper program scaffold\"\n",
        &package,
    )?;
    if !original.dependencies.is_empty() {
        replace(
            &mut cargo,
            &format!("{dependency}\n"),
            &format!("{dependency}\n{}\n", original.dependencies.join("\n")),
        )?;
    }
    if !original.overflow_checks {
        replace(
            &mut cargo,
            "# Application arithmetic keeps overflow checks enabled.\n[profile.release]\noverflow-checks = true\n",
            "# The original program did not check arithmetic overflow in release\n# builds, so this one does not either. Set `true` to check it.\n[profile.release]\noverflow-checks = false\n",
        )?;
        // With the checks off for the whole build, the overrides that turn
        // them off for Hopper's own crates say nothing, and their comment
        // would claim the program keeps them.
        replace(
            &mut cargo,
            "\n# The reviewed Hopper substrate opts back out of overflow checks: its\n# arithmetic is explicitly checked/widened where it matters and its parsing\n# loops are bounds-guarded by construction, so the flag only adds flat CU\n# there. YOUR program crate keeps full checking. This mirrors the Hopper\n# workspace's own release profile, which is the configuration used for its\n# published CU figures.\n[profile.release.package.hopper-native]\noverflow-checks = false\n[profile.release.package.hopper-runtime]\noverflow-checks = false\n[profile.release.package.hopper-lang]\noverflow-checks = false\n",
            "",
        )?;
    }
    if !original.features.is_empty() {
        cargo.push_str("\n[features]\n");
        for line in &original.features {
            cargo.push_str(line);
            cargo.push('\n');
        }
    }
    cargo.push_str("\n[workspace]\n");
    Ok(cargo)
}

/// The Hopper dependency with the features the port uses added to its
/// list.
fn with_features(dependency: &str, features: &[String]) -> Result<String, String> {
    if features.is_empty() {
        return Ok(dependency.to_owned());
    }
    let at = dependency
        .rfind("] }")
        .ok_or("the Hopper dependency has no feature list")?;
    let empty = dependency[..at].trim_end().ends_with('[');
    let added: Vec<String> = features.iter().map(|f| format!("\"{f}\"")).collect();
    let mut out = dependency.to_owned();
    out.insert_str(
        at,
        &if empty {
            added.join(", ")
        } else {
            format!(", {}", added.join(", "))
        },
    );
    Ok(out)
}

/// Rewrite an Anchor, Quasar or Pinocchio crate's source as a Hopper crate.
fn rewrite(args: &[String]) -> Result<String, String> {
    let mut opts = BTreeMap::new();
    for pair in args.chunks(2) {
        if pair.len() != 2
            || !matches!(pair[0].as_str(), "--source" | "--out" | "--local-hopper")
            || opts.insert(pair[0].as_str(), Path::new(&pair[1])).is_some()
        {
            return Err(USAGE.into());
        }
    }
    let root = *opts.get("--source").ok_or(USAGE)?;
    let out = *opts.get("--out").ok_or(USAGE)?;
    let translated = translate::translate(root)?;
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
    if let Some(local) = &local {
        if !local.join("Cargo.toml").is_file() {
            return Err(format!(
                "{} has no Cargo.toml. --local-hopper names the root of a Hopper checkout",
                local.display()
            ));
        }
    }
    let original = manifest::read_original(root, &translated.names(), translated.replaced())?;
    let dependency = with_features(
        &render_hopper_dependency(path, Template::Minimal),
        &translated.features,
    )?;
    let cargo = port_manifest(&original, &dependency)?;
    let porting = porting(root, &translated, &original);
    let left = original.notes.len() + translated.notes.len();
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
        for (relative, text) in &translated.files {
            let to = stage.path().join("src").join(relative);
            fs::create_dir_all(to.parent().expect("under src"))?;
            fs::write(to, text)?;
        }
        fs::write(stage.path().join("Cargo.toml"), &cargo)?;
        fs::write(stage.path().join("PORTING.md"), &porting)?;
        stage.publish(out)
    };
    write().map_err(|e| format!("create {}: {e}", out.display()))?;
    let status = match translated.required {
        0 => String::new(),
        1 => " One missing check blocks compilation.".to_owned(),
        n => format!(" {n} missing checks block compilation."),
    };
    Ok(format!(
        "Rewrote {} handlers in {} files.{status} See {left} notes in {}/PORTING.md.",
        translated.handlers,
        translated.files.len(),
        out.display()
    ))
}

/// What the replacement is told about the accounts it adds. The accounts
/// the original created are read as they are, so the smaller forms are for
/// new state only.
const NEW_ACCOUNTS_NOTE: &str = "// Accounts the original created keep the bytes it gave them, with the\n// eight-byte discriminator first: read them through `original`. An\n// account this program adds needs no discriminator.\n// `#[account(tag0, seeds = [..])]` stores no header and closes with one\n// tag byte, and `keep_bump` keeps the bump before it so the account can\n// sign.\n\n";

/// The return types a handler publishes as return data by declaring them.
fn return_type(ty: &Value) -> Option<String> {
    if let Some(atom) = ty.as_str() {
        return match atom {
            "pubkey" | "publicKey" => Some("Address".into()),
            "u8" | "u16" | "u32" | "u64" | "u128" | "i8" | "i16" | "i32" | "i64" | "i128"
            | "bool" => Some(atom.into()),
            _ => None,
        };
    }
    let [element, length] = ty.get("array")?.as_array()?.as_slice() else {
        return None;
    };
    let element = element.as_str()?;
    let length = length.as_u64()?;
    // A typed return must fit Solana's return-data buffer and occupy at least one byte.
    if matches!(element, "u8" | "i8") && (1..=1024).contains(&length) {
        return Some(format!("[{element}; {length}]"));
    }
    None
}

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

/// The importer's type name for an instruction or its accounts.
fn pascal(snake: &str) -> String {
    snake
        .split('_')
        .filter(|s| !s.is_empty())
        .map(|s| s[..1].to_uppercase() + &s[1..])
        .collect()
}

/// The `docs` of an IDL entry, each as one line that can follow `///`.
/// The IDL is somebody else's file: a line break in it must not end the
/// comment it is written into.
fn docs(entry: &Value, indent: &str, out: &mut String) {
    for line in entry
        .get("docs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let line: String = line.chars().filter(|c| !c.is_control()).collect();
        writeln!(out, "{indent}/// {}", line.trim()).unwrap();
    }
}

/// One seed of a derived address, in words.
fn seed_note(seed: &Value) -> String {
    let path = seed
        .get("path")
        .and_then(Value::as_str)
        .filter(|path| {
            !path.is_empty()
                && path
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.')
        })
        .unwrap_or("?");
    match seed.get("kind").and_then(Value::as_str) {
        Some("const") => {
            let bytes: Option<Vec<u8>> =
                seed.get("value").and_then(Value::as_array).and_then(|v| {
                    v.iter()
                        .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                        .collect()
                });
            match bytes {
                Some(bytes)
                    if !bytes.is_empty()
                        && bytes
                            .iter()
                            .all(|b| b.is_ascii_alphanumeric() || b"_-. ".contains(b)) =>
                {
                    format!("b\"{}\"", String::from_utf8_lossy(&bytes))
                }
                Some(bytes) => format!("{bytes:?}"),
                None => "a constant".into(),
            }
        }
        Some("account") => format!("the account {path}"),
        Some("arg") => format!("the argument {path}"),
        _ => "a seed this does not read".into(),
    }
}

/// The one address the IDL allows this account, when it is 32 bytes of
/// base58. The stub checks it, as the original does.
fn fixed_address(account: &Value) -> Option<&str> {
    account
        .get("address")
        .and_then(Value::as_str)
        .filter(|address| {
            let mut bytes = [0u8; 32];
            matches!(bs58::decode(address).onto(&mut bytes), Ok(32))
        })
}

/// What the IDL says about one account beyond its flags. The stub checks a
/// fixed address and nothing else here, so the other lines are comments
/// for the port's author.
fn account_notes(account: &Value, out: &mut String) {
    if fixed_address(account).is_some() {
        out.push_str("    // The original fixes this address, and so does this. Anchor answers\n");
        out.push_str("    // another account here with 2012, or 3008 for a program and 3015\n");
        out.push_str("    // for a sysvar.\n");
    }
    if let Some(seeds) = account.pointer("/pda/seeds").and_then(Value::as_array) {
        let seeds: Vec<String> = seeds.iter().map(seed_note).collect();
        let program = account
            .pointer("/pda/program")
            .map(|program| format!(", under the program given by {}", seed_note(program)))
            .unwrap_or_default();
        writeln!(
            out,
            "    // The original derives this address from the seeds [{}]{program}.",
            seeds.join(", ")
        )
        .unwrap();
    }
    let relations: Vec<&str> = account
        .get("relations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| {
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .collect();
    if !relations.is_empty() {
        writeln!(
            out,
            "    // The original checks that these accounts name this one: {}.",
            relations.join(", ")
        )
        .unwrap();
    }
}

fn account_fields(
    accounts: &[Value],
    prefix: &str,
    used: &mut BTreeSet<String>,
    source_fields: Option<&source::FieldNotes>,
    fields: &mut String,
) -> Result<(), String> {
    for account in accounts {
        let name = format!("{prefix}{}", identifier(account)?);
        if let Some(group) = account.get("accounts") {
            account_fields(
                group.as_array().ok_or("expected an account group")?,
                &format!("{name}_"),
                used,
                None,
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
        docs(account, "    ", fields);
        if let Some(notes) = source_fields.and_then(|lookup| lookup.get(&name)) {
            for note in notes {
                for line in note.lines() {
                    writeln!(fields, "    // {}", line.trim()).unwrap();
                }
            }
        }
        account_notes(account, fields);
        let mut rules = Vec::new();
        if flag("writable", "isMut")? {
            rules.push("mut".to_string());
        }
        if !account["address"].is_null() {
            let address = fixed_address(account).ok_or_else(|| {
                format!(
                    "invalid fixed address on account {name}: expected a 32-byte base58 public key"
                )
            })?;
            rules.push(format!("address = ::hopper::address!(\"{address}\")"));
        }
        if !rules.is_empty() {
            writeln!(fields, "    #[account({})]", rules.join(", ")).unwrap();
        }
        if flag("optional", "isOptional")? {
            writeln!(fields, "    pub {name}: Option<{ty}>,").unwrap();
        } else {
            writeln!(fields, "    pub {name}: {ty},").unwrap();
        }
    }
    Ok(())
}

/// Anchor's IDL describes how its client finds a PDA. It omits the
/// program's bump expression. Generate canonical checks only when the port
/// author has confirmed that policy for the original program.
fn pda_checks(ix: &Value) -> Result<String, String> {
    fn collect<'a>(
        entries: &'a [Value],
        path: &str,
        field: &str,
        leaves: &mut Vec<(String, String, &'a Value)>,
    ) -> Result<(), String> {
        for entry in entries {
            let key = format!("{field}{}", identifier(entry)?);
            let path = format!("{path}{}", entry["name"].as_str().unwrap());
            if let Some(children) = entry["accounts"].as_array() {
                collect(children, &format!("{path}."), &format!("{key}_"), leaves)?;
            } else {
                leaves.push((path, key, entry));
            }
        }
        Ok(())
    }
    let mut leaves = Vec::new();
    collect(
        ix["accounts"].as_array().ok_or("missing accounts")?,
        "",
        "",
        &mut leaves,
    )?;
    let account_key = |seed: &Value| -> Option<String> {
        // Anchor names the account type when the seed reads account data.
        if !seed["account"].is_null() {
            return None;
        }
        let path = seed["path"].as_str()?;
        let (_, key, account) = leaves.iter().find(|(name, _, _)| name == path)?;
        if account["optional"] == true || account["isOptional"] == true {
            return None;
        }
        Some(format!("_ctx.accounts.{key}.key()"))
    };
    let bytes = |seed: &Value| -> Option<Vec<u8>> {
        seed["value"]
            .as_array()?
            .iter()
            .map(|v| u8::try_from(v.as_u64()?).ok())
            .collect()
    };
    let mut checks = String::new();
    // Keep the original order so two failed checks report the first account.
    for (path, field, account) in &leaves {
        let Some(pda) = account.get("pda").filter(|v| !v.is_null()) else {
            continue;
        };
        let fail = || {
            format!(
                "cannot generate the canonical PDA check for {}.{path}: {pda}",
                ix["name"]
            )
        };
        let seeds = pda["seeds"]
            .as_array()
            .filter(|s| s.len() < 16)
            .ok_or_else(fail)?;
        let mut operands = Vec::new();
        for seed in seeds {
            let operand = match seed["kind"].as_str() {
                Some("const") => bytes(seed)
                    .filter(|v| v.len() <= 32)
                    .map(|v| format!("&{v:?}")),
                Some("account") => account_key(seed).map(|a| format!("{a}.as_array()")),
                Some("arg") => {
                    let arg = ix["args"]
                        .as_array()
                        .and_then(|args| args.iter().find(|a| a["name"] == seed["path"]))
                        .ok_or_else(fail)?;
                    let name = identifier(arg)?;
                    match arg["type"].as_str() {
                        Some(
                            "u8" | "u16" | "u32" | "u64" | "u128" | "i8" | "i16" | "i32" | "i64"
                            | "i128",
                        ) => Some(format!("&_args.{name}.to_le_bytes()")),
                        Some("string") => Some(format!("_args.{name}.as_bytes()")),
                        Some("bytes") => Some(format!("_args.{name}")),
                        Some("pubkey" | "publicKey") => Some(format!("_args.{name}.as_array()")),
                        _ => None,
                    }
                }
                _ => None,
            }
            .ok_or_else(fail)?;
            operands.push(operand);
        }
        let program = match pda.get("program") {
            None | Some(Value::Null) => "_ctx.program_id()".into(),
            Some(seed) if seed["kind"] == "account" => account_key(seed).ok_or_else(fail)?,
            Some(seed) if seed["kind"] == "const" => {
                let address = bytes(seed).filter(|v| v.len() == 32).ok_or_else(fail)?;
                format!(
                    "&::hopper::address!(\"{}\")",
                    bs58::encode(address).into_string()
                )
            }
            _ => return Err(fail()),
        };
        let optional = account["optional"] == true || account["isOptional"] == true;
        let (indent, target) = if optional {
            writeln!(
                checks,
                "        if let Some(account) = &_ctx.accounts.{field} {{"
            )
            .unwrap();
            ("            ", "account.key()".into())
        } else {
            ("        ", format!("_ctx.accounts.{field}.key()"))
        };
        writeln!(checks, "{indent}let (expected, _) = ::hopper::hopper_runtime::pda::try_find_program_address(&[{}], {program}).map_err(|_| ProgramError::Custom(2006))?;", operands.join(", ")).unwrap();
        writeln!(
            checks,
            "{indent}if &expected != {target} {{ return Err(ProgramError::Custom(2006)); }}"
        )
        .unwrap();
        if optional {
            checks.push_str("        }\n");
        }
    }
    Ok(checks)
}

fn generate(args: &[String]) -> Result<usize, String> {
    let mut opts = BTreeMap::new();
    for pair in args.chunks(2) {
        if pair.len() != 2
            || !matches!(
                pair[0].as_str(),
                "--idl" | "--out" | "--crate" | "--local-hopper" | "--pda-bumps"
            )
            || opts.insert(pair[0].as_str(), Path::new(&pair[1])).is_some()
        {
            return Err(USAGE.into());
        }
    }
    let canonical = match opts.get("--pda-bumps").map(|p| p.to_str()) {
        None => false,
        Some(Some("canonical")) => true,
        _ => return Err(USAGE.into()),
    };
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
        .map(|path| source::Source::read(path))
        .transpose()?;
    let takes_arguments = |ix: &Value| ix["args"].as_array().is_some_and(|args| !args.is_empty());
    // A replacement must name an unsupported argument before its handler can run.
    let decoded = instructions.iter().any(takes_arguments);
    let mut source = String::from(
        "#![cfg_attr(target_os = \"solana\", no_std)]\n\nuse hopper::prelude::*;\nhopper::nostd_runtime!();\n",
    );
    source.push_str(if decoded {
        "hopper::declare_program!(original, \"idl/original.json\", decode_checked { * });\n\n"
    } else {
        "hopper::declare_program!(original, \"idl/original.json\");\n\n"
    });
    source.push_str(NEW_ACCOUNTS_NOTE);
    let mut handlers = String::from("#[program(discriminators = \"idl/original.json\", require_all_instructions, unknown_discriminator_error = 101)]\nmod replacement {\n    use super::*;\n");
    if decoded {
        handlers.push_str(
            "\n    // Anchor answers arguments it cannot read with error 102.\n    fn invalid_arguments(_: ProgramError) -> ProgramError {\n        ProgramError::Custom(102)\n    }\n",
        );
    }
    let mut names = BTreeSet::new();
    let mut context_names = BTreeSet::new();
    for ix in instructions {
        let name = identifier(ix)?;
        if !names.insert(name.clone()) {
            return Err(format!("duplicate instruction {name}"));
        }
        if original
            .as_ref()
            .is_some_and(|set| !set.handlers.contains_key(&name))
        {
            return Err(format!(
                "IDL handler {name} is missing from the supplied Anchor crate"
            ));
        }
        let source_fields = original
            .as_ref()
            .and_then(|original| original.fields(&name));
        if let Some(context) = original
            .as_ref()
            .and_then(|original| original.handlers.get(&name))
        {
            if source_fields.is_none() {
                if let Some(context) = context {
                    writeln!(source, "// Review the original `{name}` context `{context}` for its field types and constraints.").unwrap();
                } else {
                    writeln!(
                        source,
                        "// Review the account context for `{name}` in the original build."
                    )
                    .unwrap();
                }
            }
        }
        let mut fields = String::new();
        account_fields(
            ix["accounts"]
                .as_array()
                .ok_or("expected an instruction account list")?,
            "",
            &mut BTreeSet::new(),
            source_fields,
            &mut fields,
        )
        .map_err(|e| format!("instruction {name}: {e}"))?;
        let ty = pascal(&name);
        let mut context = "&mut Context<'_>".to_owned();
        if !fields.is_empty() {
            let ty = format!("{ty}Accounts");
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
        handlers.push('\n');
        docs(ix, "    ", &mut handlers);
        let mut parameters = format!("_ctx: {context}");
        if takes_arguments(ix) {
            writeln!(handlers, "    #[instruction(parse_tail = original::inputs::{ty}::parse, decode_error = invalid_arguments)]").unwrap();
            write!(parameters, ", _args: original::inputs::{ty}").unwrap();
        } else {
            handlers.push_str("    #[instruction]\n");
        }
        let output = match ix.get("returns") {
            None | Some(Value::Null) => "ProgramResult".to_owned(),
            Some(other) => {
                if let Some(ty) = return_type(other) {
                    format!("Result<{ty}, ProgramError>")
                } else {
                    writeln!(
                        handlers,
                        "    // The original publishes return data of the IDL type {other}."
                    )
                    .unwrap();
                    "ProgramResult".to_owned()
                }
            }
        };
        let checks = if canonical {
            pda_checks(ix)?
        } else {
            String::new()
        };
        writeln!(handlers, "    pub fn {name}({parameters}) -> {output} {{\n{checks}        Err(ProgramError::InvalidInstructionData)\n    }}").unwrap();
    }
    if let Some(original) = &original {
        for (name, context) in &original.handlers {
            if context.is_some() && !names.contains(name) {
                writeln!(source, "// Check source handler `{name}`: the supplied IDL has no matching instruction.").unwrap();
            }
        }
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
    if args == ["--help"] || args == ["-h"] {
        println!("{USAGE}");
        return;
    }
    if args.iter().any(|arg| arg == "--source") {
        match rewrite(args) {
            Ok(summary) => println!("{summary}"),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    match generate(args) {
        Ok(n) => println!("Created {n} handler stubs. Each takes the original accounts and typed arguments and refuses the call. Implement the original constraints, return encodings, business rules and errors before upgrading."),
        Err(e) => { eprintln!("{e}"); std::process::exit(1); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ported(doc: &Value) -> (String, crate::sdk_dir::Staging, Vec<String>) {
        let root = crate::sdk_dir::Staging::new(&std::env::temp_dir(), Path::new("")).unwrap();
        let idl = root.path().join("bridge.json");
        let output = root.path().join("replacement");
        fs::write(&idl, serde_json::to_string_pretty(doc).unwrap()).unwrap();
        let args = vec![
            "--idl".into(),
            idl.display().to_string(),
            "--out".into(),
            output.display().to_string(),
        ];
        generate(&args).unwrap();
        let code = fs::read_to_string(output.join("src/lib.rs")).unwrap();
        syn::parse_file(&code).unwrap();
        (code, root, args)
    }

    #[test]
    fn port_keeps_the_original_interface_and_refuses_to_overwrite() {
        let doc = json!({"metadata":{"spec":"0.1.0"}, "instructions":[{
            "name":"settleFee","discriminator":[23, 91],"accounts":[
                {"name":"book","accounts":[{"name":"payer","writable":true,"signer":true}]},
                {"name":"tip","optional":true}],"args":[]
        }],"errors":[{"name":"FeeTooHigh","code":6084}]});
        let (code, root, args) = ported(&doc);
        let output = root.path().join("replacement");
        assert_eq!(
            fs::read_to_string(output.join("idl/original.json")).unwrap(),
            serde_json::to_string_pretty(&doc).unwrap()
        );
        for item in [
            "hopper::declare_program!(original, \"idl/original.json\");",
            "// account this program adds needs no discriminator.\n// `#[account(tag0, seeds = [..])]` stores no header and closes with one\n",
            "    #[instruction]\n    pub fn settle_fee(_ctx: Ctx<SettleFeeAccounts>) -> ProgramResult {",
            "#[account(mut)]\n    pub book_payer: Signer",
            "pub tip: Option<UncheckedAccount",
            "FEE_TOO_HIGH: u32 = 6084",
            "Err(ProgramError::InvalidInstructionData)",
        ] {
            assert!(code.contains(item), "{item}");
        }
        // No instruction takes arguments, so nothing is decoded.
        assert!(!code.contains("invalid_arguments"));
        assert!(generate(&args).unwrap_err().contains("already exists"));
        assert_eq!(fs::read_to_string(output.join("src/lib.rs")).unwrap(), code);
    }

    #[test]
    fn source_review_follows_the_handler_context_and_lists_missing_selectors() {
        let doc = json!({"instructions":[{"name":"transferAuthority","accounts":[
            {"name":"config"}, {"name":"admin","isSigner":true}], "args":[]}]});
        let (_, root, mut args) = ported(&doc);
        let src = root.path().join("src");
        fs::create_dir(&src).unwrap();
        fs::write(
            src.join("lib.rs"),
            r#"
            #[program] mod faucet {
                use super::*;
                pub fn transfer_authority(ctx: Context<Transfer>) {}
                pub fn initialize(ctx: Context<Create>) {}
                pub fn helper() {}
            }
            #[derive(Accounts)] struct Transfer<'a> {
                #[account(seeds = [b"config", admin.key().as_ref()], bump, has_one = admin)]
                config: Account<'a, Config>,
                admin: Signer<'a>,
            }
        "#,
        )
        .unwrap();
        let out = root.path().join("from-source");
        args[3] = out.display().to_string();
        args.extend(["--crate".into(), root.path().display().to_string()]);
        generate(&args).unwrap();
        let body = fs::read_to_string(out.join("src/lib.rs")).unwrap();
        syn::parse_file(&body).unwrap();
        assert!(body.contains("Review src/lib.rs Transfer.config"));
        assert!(body.lines().any(|line| line.trim().starts_with("//")
            && line.contains("has_one = admin")
            && line.contains("seeds")));
        assert!(body.contains("Check source handler `initialize`"));
        assert!(!body.contains("Check source handler `helper`"));
        assert!(body.contains("Err(ProgramError::InvalidInstructionData)"));

        let path = src.join("lib.rs");
        let original = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            original.replace("use super::*;", "use super::*; use external::Transfer;"),
        )
        .unwrap();
        let source = source::Source::read(root.path()).unwrap();
        assert!(source.fields("transfer_authority").is_none());
        let conditional = original.replace(
            "pub fn helper() {}",
            "#[cfg(feature = \"other\")] pub fn transfer_authority(ctx: Context<Elsewhere>) {}",
        );
        fs::write(path, conditional).unwrap();
        let source = source::Source::read(root.path()).unwrap();
        assert!(source.fields("transfer_authority").is_none());
    }

    #[test]
    fn port_preserves_byte_key_and_byte_array_returns() {
        for (wire, expected) in [
            (json!("i8"), "i8"),
            (json!("u8"), "u8"),
            (json!("publicKey"), "Address"),
            (json!("pubkey"), "Address"),
            (json!({"array":["i8", 1]}), "[i8; 1]"),
            (json!({"array":["u8", 1024]}), "[u8; 1024]"),
        ] {
            let (body, _root, _) = ported(
                &json!({"instructions":[{"name":"read","accounts":[],"args":[],"returns":wire}]}),
            );
            assert!(body.contains(&format!("-> Result<{expected}, ProgramError>")));
        }
        for wire in [
            json!({"array":["u8", 0]}),
            json!({"array":["u8", 1025]}),
            json!({"array":["bool", 8]}),
        ] {
            assert!(return_type(&wire).is_none());
        }
    }

    #[test]
    fn malformed_fixed_addresses_stop_before_the_scaffold_is_written() {
        let root = crate::sdk_dir::Staging::new(&std::env::temp_dir(), Path::new("")).unwrap();
        let idl = root.path().join("bad.json");
        let out = root.path().join("port");
        for bad in [
            json!("abcd"),
            json!(42),
            json!(""),
            json!("not an address\n#[cfg(any())]"),
        ] {
            fs::write(
                &idl,
                json!({"instructions":[{"name":"pay","args":[],"accounts":[
                {"name":"vault","accounts":[{"name":"bank","address":bad}]}]}]})
                .to_string(),
            )
            .unwrap();
            let err = generate(&[
                "--idl".into(),
                idl.display().to_string(),
                "--out".into(),
                out.display().to_string(),
            ])
            .unwrap_err();
            assert!(
                err.contains("invalid fixed address on account vault_bank"),
                "{err}"
            );
            assert!(!out.exists());
        }
    }

    #[test]
    fn canonical_checks_resolve_forward_keys_and_refuse_partial_recipes() {
        let mut ix = json!({"name":"route","args":[{"name":"routeId","type":"u64"}],
            "accounts":[{"name":"vault","optional":true,"pda":{"seeds":[
                {"kind":"const","value":[0,255]},{"kind":"arg","path":"routeId"},
                {"kind":"account","path":"group.owner"}],"program":{"kind":"account","path":"group.router"}}},
                {"name":"group","accounts":[{"name":"owner"},{"name":"router"}]}]});
        let checks = pda_checks(&ix).unwrap();
        assert!(checks.contains("if let Some(account) = &_ctx.accounts.vault"));
        assert!(checks.contains("&[&[0, 255], &_args.route_id.to_le_bytes(), _ctx.accounts.group_owner.key().as_array()], _ctx.accounts.group_router.key()"));
        assert!(checks.contains("Custom(2006)"));
        ix["accounts"][0]["pda"]["seeds"][1]["path"] = json!("missing");
        assert!(pda_checks(&ix).unwrap_err().contains("vault"));
        ix["accounts"][0]["pda"]["seeds"] = json!([]);
        ix["accounts"][0]["pda"]["program"] = json!({"kind":"const","value":[1,2]});
        assert!(pda_checks(&ix).is_err());
    }

    #[test]
    fn a_stub_takes_the_arguments_and_names_what_the_idl_says_of_each_account() {
        let doc = json!({"instructions":[
            {"name":"openVault","docs":["Open a vault.\nmod injected {}"],"discriminator":[1],
             "accounts":[
                {"name":"vault","writable":true,"docs":["Where the funds rest."],"pda":{"seeds":[
                    {"kind":"const","value":[118,97,117,108,116]},
                    {"kind":"account","path":"owner"},
                    {"kind":"arg","path":"id"},
                    {"kind":"const","value":[0,255]}]}},
                {"name":"owner","signer":true,"relations":["vault"]},
                {"name":"systemProgram","address":"11111111111111111111111111111111"},
                {"name":"clock","writable":true,"optional":true,
                 "address":"SysvarC1ock11111111111111111111111111111111"}],
             "args":[{"name":"id","type":"u64"}],"returns":"u64"},
            {"name":"label","discriminator":[2],"accounts":[],
             "args":[{"name":"text","type":"string"}],"returns":"string"},
            {"name":"ping","discriminator":[3],"accounts":[],"args":[]}]});
        let (code, _root, _) = ported(&doc);
        for item in [
            "hopper::declare_program!(original, \"idl/original.json\", decode_checked { * });",
            "    fn invalid_arguments(_: ProgramError) -> ProgramError {\n        ProgramError::Custom(102)\n    }",
            // A line break in the IDL's text stays inside the comment.
            "    /// Open a vault.mod injected {}\n    #[instruction(parse_tail = original::inputs::OpenVault::parse, decode_error = invalid_arguments)]\n    pub fn open_vault(_ctx: Ctx<OpenVaultAccounts>, _args: original::inputs::OpenVault) -> Result<u64, ProgramError> {",
            "    /// Where the funds rest.\n    // The original derives this address from the seeds [b\"vault\", the account owner, the argument id, [0, 255]].\n    #[account(mut)]\n    pub vault: UncheckedAccount<'info>,",
            "    // The original checks that these accounts name this one: vault.\n    pub owner: Signer<'info>,",
            // An address the IDL fixes is checked, not noted.
            "    // The original fixes this address, and so does this. Anchor answers\n    // another account here with 2012, or 3008 for a program and 3015\n    // for a sysvar.\n    #[account(address = ::hopper::address!(\"11111111111111111111111111111111\"))]\n    pub system_program: UncheckedAccount<'info>,",
            "    #[account(mut, address = ::hopper::address!(\"SysvarC1ock11111111111111111111111111111111\"))]\n    pub clock: Option<UncheckedAccount<'info>>,",
            "    // The original publishes return data of the IDL type \"string\".\n    pub fn label(_ctx: &mut Context<'_>, _args: original::inputs::Label) -> ProgramResult {",
            "    #[instruction]\n    pub fn ping(_ctx: &mut Context<'_>) -> ProgramResult {",
        ] {
            assert!(code.contains(item), "{item}\n{code}");
        }
    }

    fn original(overflow_checks: bool) -> manifest::Original {
        manifest::Original {
            name: "ledger".into(),
            version: "\"0.4.2\"".into(),
            edition: "2024".into(),
            package: vec![
                "authors = [\"Ledger Team\"]".into(),
                "license = \"MIT\"".into(),
            ],
            dependencies: vec!["bytemuck = \"1\"".into()],
            features: vec!["no-entrypoint = []".into()],
            overflow_checks,
            overflow_from: "the original's `[profile.release]`".into(),
            notes: Vec::new(),
        }
    }

    #[test]
    fn a_feature_the_port_uses_joins_the_hopper_dependency() {
        let dependency = render_hopper_dependency(None, Template::Minimal);
        assert_eq!(with_features(&dependency, &[]).unwrap(), dependency);
        let legacy = with_features(&dependency, &["legacy-token-instructions".into()]).unwrap();
        let table: toml::Table = port_manifest(&original(true), &legacy)
            .unwrap()
            .parse()
            .unwrap();
        let features: Vec<&str> = table["dependencies"]["hopper"]["features"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(toml::Value::as_str)
            .collect();
        assert!(features.contains(&"proc-macros"), "{features:?}");
        assert!(
            features.contains(&"legacy-token-instructions"),
            "{features:?}"
        );
        let bare = "hopper = { path = \"x\", features = [] }";
        assert_eq!(
            with_features(bare, &["a".into(), "b".into()]).unwrap(),
            "hopper = { path = \"x\", features = [\"a\", \"b\"] }"
        );
    }

    #[test]
    fn a_source_port_manifest_keeps_the_edition_dependencies_and_overflow_setting() {
        let dependency = render_hopper_dependency(None, Template::Minimal);
        for checks in [true, false] {
            let cargo = port_manifest(&original(checks), &dependency).unwrap();
            let table: toml::Table = cargo.parse().unwrap();
            assert_eq!(table["package"]["name"].as_str(), Some("ledger"));
            assert_eq!(table["package"]["version"].as_str(), Some("0.4.2"));
            assert_eq!(table["package"]["edition"].as_str(), Some("2024"));
            // The program's license, and no description or `publish` the
            // original did not write.
            assert_eq!(table["package"]["license"].as_str(), Some("MIT"));
            assert!(table["package"].get("authors").is_some(), "{cargo}");
            assert!(table["package"].get("description").is_none(), "{cargo}");
            assert!(table["package"].get("publish").is_none(), "{cargo}");
            assert!(!cargo.contains("scaffold"), "{cargo}");
            assert!(table["dependencies"].get("bytemuck").is_some(), "{cargo}");
            assert!(table["dependencies"].get("hopper").is_some(), "{cargo}");
            assert!(table["features"].get("no-entrypoint").is_some(), "{cargo}");
            assert!(table.contains_key("workspace"), "{cargo}");
            let release = &table["profile"]["release"];
            assert_eq!(
                release["overflow-checks"].as_bool(),
                Some(checks),
                "{cargo}"
            );
            // The per-crate overrides only mean something while the
            // program itself keeps the checks.
            assert_eq!(release.get("package").is_some(), checks, "{cargo}");
            assert_eq!(cargo.contains("keeps full checking"), checks, "{cargo}");
        }
    }
}
