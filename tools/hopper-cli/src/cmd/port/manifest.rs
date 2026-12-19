//! What a source port keeps from the original crate's manifest: its name,
//! version and edition, what the package says about itself (authors,
//! description, license and the like), its other dependencies, its
//! features, and whether its release build checked arithmetic overflow.

use std::fs;
use std::path::{Component, Path, PathBuf};
use toml::{Table, Value};

/// What the port's `Cargo.toml` takes from the original's.
pub struct Original {
    pub name: String,
    /// The version, as TOML writes it.
    pub version: String,
    pub edition: String,
    /// Lines for `[package]` after the edition: the keys in [`CARRIED`] the
    /// original set.
    pub package: Vec<String>,
    /// Lines for `[dependencies]`, without the framework's own crates and
    /// without the crates the port's source no longer names.
    pub dependencies: Vec<String>,
    /// Lines for `[features]`.
    pub features: Vec<String>,
    /// Whether the original's release build checked arithmetic overflow.
    pub overflow_checks: bool,
    /// Where that setting came from.
    pub overflow_from: String,
    pub notes: Vec<String>,
}

/// The `[package]` keys a port keeps as the original wrote them: who wrote
/// the program, under what license, and where it lives. The port is the
/// same program, so none of them is the translator's to choose.
pub const CARRIED: &[&str] = &[
    "authors",
    "description",
    "license",
    "license-file",
    "readme",
    "repository",
    "homepage",
    "documentation",
    "keywords",
    "categories",
    "publish",
];

/// A `[package]` value, read through `[workspace.package]` where the crate
/// inherits it, with the directory a path in it is written against. `None`
/// where the workspace has no such value.
fn package_value(
    name: &str,
    value: &Value,
    root: &Path,
    workspace: &Option<(PathBuf, Table)>,
) -> Option<(Value, PathBuf)> {
    match value {
        Value::Table(t) if t.get("workspace").and_then(Value::as_bool) == Some(true) => {
            let (dir, table) = workspace.as_ref()?;
            let shared = table.get("package")?.get(name)?.clone();
            Some((shared, dir.clone()))
        }
        other => Some((other.clone(), root.to_path_buf())),
    }
}

/// Anchor's and Quasar's own crates, which Hopper replaces.
fn framework(name: &str) -> bool {
    ["anchor-", "anchor_", "quasar-", "quasar_"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn read(path: &Path) -> Result<Table, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    text.parse::<Table>()
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// `*` matches any run of characters within one path component.
fn glob(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((head, tail)) => {
            let Some(rest) = name.strip_prefix(head) else {
                return false;
            };
            (0..=rest.len())
                .filter(|at| rest.is_char_boundary(*at))
                .any(|at| glob(tail, &rest[at..]))
        }
    }
}

fn parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// Whether the workspace at `dir` lists the crate at `root`.
fn member(dir: &Path, workspace: &Table, root: &Path) -> bool {
    let Ok(relative) = root.strip_prefix(dir) else {
        return false;
    };
    let relative = parts(relative);
    if relative.is_empty() {
        return true;
    }
    let listed = |key: &str| -> bool {
        workspace
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|pattern| {
                let pattern = parts(Path::new(pattern));
                pattern.len() == relative.len()
                    && pattern.iter().zip(&relative).all(|(p, r)| glob(p, r))
            })
    };
    listed("members") && !listed("exclude")
}

/// The workspace the crate builds in, if it builds in one.
fn workspace(root: &Path, own: &Table) -> Result<Option<(PathBuf, Table)>, String> {
    if let Some(Value::Table(table)) = own.get("workspace") {
        return Ok(Some((root.to_path_buf(), table.clone())));
    }
    if let Some(dir) = own
        .get("package")
        .and_then(|p| p.get("workspace"))
        .and_then(Value::as_str)
    {
        let dir = root.join(dir);
        let manifest = read(&dir.join("Cargo.toml"))?;
        let table = manifest.get("workspace").and_then(Value::as_table).cloned();
        return Ok(table.map(|table| (dir, table)));
    }
    let mut dir = root.to_path_buf();
    while dir.pop() {
        let path = dir.join("Cargo.toml");
        if !path.is_file() {
            continue;
        }
        if let Some(Value::Table(table)) = read(&path)?.get("workspace") {
            // Cargo stops at the first workspace above the crate. One that
            // does not list it builds the crate on its own.
            return Ok(member(&dir, table, root).then(|| (dir, table.clone())));
        }
    }
    Ok(None)
}

/// A key as TOML writes it.
fn key(name: &str) -> String {
    if !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        name.to_owned()
    } else {
        Value::String(name.to_owned()).to_string()
    }
}

/// A value on one line.
fn inline(value: &Value) -> String {
    match value {
        Value::Table(table) => {
            let pairs: Vec<String> = table
                .iter()
                .map(|(k, v)| format!("{} = {}", key(k), inline(v)))
                .collect();
            format!("{{ {} }}", pairs.join(", "))
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(inline).collect();
            format!("[{}]", items.join(", "))
        }
        other => other.to_string(),
    }
}

/// A dependency's `path`, made absolute against the manifest it was in.
fn rebase(spec: &mut Table, from: &Path) {
    if let Some(Value::String(path)) = spec.get_mut("path") {
        let joined = from.join(&*path);
        *path = joined.display().to_string().replace('\\', "/");
    }
}

/// `-C overflow-checks=..` in a `.cargo/config.toml` from the crate's
/// directory up, which overrides the profile.
fn rustflags(root: &Path) -> Option<(bool, String)> {
    fn find(value: &Value) -> Option<bool> {
        match value {
            Value::String(flags) => {
                let at = flags.find("overflow-checks")?;
                let rest = &flags[at + "overflow-checks".len()..];
                let value = rest
                    .strip_prefix('=')
                    .map(|v| v.split_whitespace().next().unwrap_or(""));
                Some(!matches!(value, Some("off" | "no" | "n" | "false")))
            }
            Value::Array(items) => items.iter().find_map(find),
            Value::Table(table) => table.values().find_map(find),
            _ => None,
        }
    }
    let mut dir = Some(root);
    while let Some(here) = dir {
        for name in ["config.toml", "config"] {
            let path = here.join(".cargo").join(name);
            if let Ok(table) = read(&path) {
                if let Some(checks) = find(&Value::Table(table)) {
                    return Some((checks, path.display().to_string().replace('\\', "/")));
                }
            }
        }
        dir = here.parent();
    }
    None
}

/// `a`, `a` and `b`, or `a`, `b` and `c`.
fn listed(names: &[String]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| format!("`{n}`")).collect();
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Reads the manifest of the crate at `root`. `names` tells whether the
/// port's source names a crate, so a dependency only the original's
/// framework used is left behind. `replaced` lists the packages Hopper
/// replaces, which are left behind either way.
pub fn read_original(
    root: &Path,
    names: &dyn Fn(&str) -> bool,
    replaced: &[&str],
) -> Result<Original, String> {
    let root = std::path::absolute(root).map_err(|e| e.to_string())?;
    if !root.join("Cargo.toml").is_file() {
        return Err(format!(
            "{} has no Cargo.toml. --source names the directory of one program crate",
            root.display()
        ));
    }
    let own = read(&root.join("Cargo.toml"))?;
    let workspace = workspace(&root, &own)?;
    let shared = |section: &str| -> Option<&Table> {
        workspace
            .as_ref()
            .and_then(|(_, table)| table.get(section))
            .and_then(Value::as_table)
    };
    let package = own.get("package").and_then(Value::as_table);
    let mut notes = Vec::new();

    let name = package
        .and_then(|p| p.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("hopper-port")
        .to_owned();
    let edition = match package.and_then(|p| p.get("edition")) {
        Some(Value::String(edition)) => Some(edition.clone()),
        Some(Value::Table(t)) if t.get("workspace").and_then(Value::as_bool) == Some(true) => {
            shared("package")
                .and_then(|p| p.get("edition"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        }
        _ => None,
    };
    let edition = match edition.as_deref() {
        Some(edition @ ("2021" | "2024")) => edition.to_owned(),
        Some(older) => {
            notes.push(format!("- `Cargo.toml`: the original used edition {older}. Hopper builds with edition 2021 or later, so the port uses 2021"));
            "2021".to_owned()
        }
        None => "2021".to_owned(),
    };

    let mut version = inline(&Value::String("0.1.0".to_owned()));
    let mut carried = Vec::new();
    let mut unread = Vec::new();
    if let Some(package) = package {
        if let Some(value) = package.get("version") {
            match package_value("version", value, &root, &workspace) {
                Some((Value::String(own), _)) => version = inline(&Value::String(own)),
                _ => notes.push("- `Cargo.toml`: the original's version comes from a workspace value the translator did not find, so the port's is 0.1.0".to_owned()),
            }
        }
        for name in CARRIED {
            let Some(value) = package.get(*name) else {
                continue;
            };
            let Some((mut value, dir)) = package_value(name, value, &root, &workspace) else {
                unread.push((*name).to_owned());
                continue;
            };
            // A file the key names, written against the manifest it was in.
            if matches!(*name, "license-file" | "readme") {
                if let Value::String(path) = &mut value {
                    *path = dir.join(&*path).display().to_string().replace('\\', "/");
                }
            }
            carried.push(format!("{} = {}", key(name), inline(&value)));
        }
        if package.contains_key("rust-version") {
            notes.push("- `Cargo.toml`: the original's `rust-version` was not carried over: the Rust the port needs is Hopper's".to_owned());
        }
        if package.contains_key("metadata") {
            notes.push("- `Cargo.toml`: `[package.metadata]` was not carried over. Copy what a tool of yours reads from it".to_owned());
        }
    }
    if !unread.is_empty() {
        let verb = if unread.len() == 1 { "comes" } else { "come" };
        notes.push(format!(
            "- `Cargo.toml`: {} {verb} from a workspace value the translator did not find, so the port leaves it out",
            listed(&unread)
        ));
    }

    // Cargo reads the release profile from the workspace root only.
    let root_manifest = match &workspace {
        Some((dir, _)) if *dir != root => Some(read(&dir.join("Cargo.toml"))?),
        _ => None,
    };
    let profile_owner = root_manifest.as_ref().unwrap_or(&own);
    let release = profile_owner
        .get("profile")
        .and_then(|p| p.get("release"))
        .and_then(Value::as_table);
    let mut overflow = release
        .and_then(|r| r.get("overflow-checks"))
        .and_then(Value::as_bool)
        .map(|checks| (checks, "its release profile".to_owned()));
    if let Some(checks) = release
        .and_then(|r| r.get("package"))
        .and_then(|p| p.get(&name))
        .and_then(|p| p.get("overflow-checks"))
        .and_then(Value::as_bool)
    {
        overflow = Some((checks, "its release profile".to_owned()));
    }
    if let Some((checks, path)) = rustflags(&root) {
        overflow = Some((checks, format!("`{path}`")));
    }
    let (overflow_checks, overflow_from) =
        overflow.unwrap_or((false, "Cargo's release default".to_owned()));

    let mut dependencies = Vec::new();
    let mut dropped = Vec::new();
    let mut unnamed = Vec::new();
    let empty = Table::new();
    let shared_dependencies = shared("dependencies").unwrap_or(&empty);
    for (name, spec) in own
        .get("dependencies")
        .and_then(Value::as_table)
        .unwrap_or(&empty)
    {
        let mut table = match spec {
            Value::String(version) => {
                let mut table = Table::new();
                table.insert("version".into(), Value::String(version.clone()));
                table
            }
            Value::Table(table) => table.clone(),
            _ => continue,
        };
        if table.remove("workspace").and_then(|v| v.as_bool()) == Some(true) {
            let Some(base) = shared_dependencies.get(name) else {
                notes.push(format!("- `Cargo.toml`: `{name}` names a workspace dependency the translator did not find, so it was not carried over"));
                continue;
            };
            let mut merged = match base {
                Value::String(version) => {
                    let mut merged = Table::new();
                    merged.insert("version".into(), Value::String(version.clone()));
                    merged
                }
                Value::Table(base) => base.clone(),
                _ => continue,
            };
            if let Some((dir, _)) = &workspace {
                rebase(&mut merged, dir);
            }
            for (k, v) in table {
                if k == "features" {
                    let features = merged
                        .entry("features")
                        .or_insert_with(|| Value::Array(Vec::new()));
                    if let (Value::Array(into), Value::Array(more)) = (features, v) {
                        for feature in more {
                            if !into.contains(&feature) {
                                into.push(feature);
                            }
                        }
                    }
                } else {
                    merged.insert(k, v);
                }
            }
            table = merged;
        } else {
            rebase(&mut table, &root);
        }
        let package = table.get("package").and_then(Value::as_str).unwrap_or(name);
        if framework(package) || replaced.contains(&package) {
            dropped.push(name.clone());
            continue;
        }
        if !names(&name.replace('-', "_")) {
            dropped.push(name.clone());
            unnamed.push(name.clone());
            continue;
        }
        dependencies.push(format!("{} = {}", key(name), inline(&Value::Table(table))));
    }

    let mut features = Vec::new();
    for (name, list) in own
        .get("features")
        .and_then(Value::as_table)
        .unwrap_or(&empty)
    {
        let kept: Vec<Value> = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|entry| {
                let target = entry.trim_start_matches("dep:");
                let krate = target.split(['/', '?']).next().unwrap_or(target);
                !framework(krate) && !dropped.iter().any(|d| d == krate)
            })
            .map(|entry| Value::String(entry.to_owned()))
            .collect();
        features.push(format!("{} = {}", key(name), inline(&Value::Array(kept))));
    }

    if !unnamed.is_empty() {
        let (pronoun, verb) = if unnamed.len() == 1 {
            ("it", "was")
        } else {
            ("them", "were")
        };
        notes.push(format!(
            "- `Cargo.toml`: {} {verb} not carried over: the port's source does not name {pronoun}. Add a dependency back if the program needs it for a feature or a link alone",
            listed(&unnamed)
        ));
    }
    // A Rust library kind beside `cdylib` makes cargo build the on-chain
    // artifact without `-C lto`; the port's template lists `cdylib` alone.
    if let Some(kind) = own
        .get("lib")
        .and_then(|lib| lib.get("crate-type"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|kind| matches!(*kind, "lib" | "rlib"))
    {
        notes.push(format!(
            "- `Cargo.toml`: the original's `crate-type` listed `{kind}`. The port builds `cdylib` alone, so the release build keeps `-C lto`. Add `{kind}` back if another crate links this one"
        ));
    }
    if own.keys().any(|k| k == "target") {
        notes.push(
            "- `Cargo.toml`: dependencies under `[target.'..']` were not carried over".to_owned(),
        );
    }
    if root.join("build.rs").is_file() {
        notes.push("- `build.rs` was not carried over".to_owned());
    }
    Ok(Original {
        name,
        version,
        edition,
        package: carried,
        dependencies,
        features,
        overflow_checks,
        overflow_from,
        notes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_member_pattern_matches_one_component() {
        assert!(glob("*", "vault"));
        assert!(glob("ex*s", "examples"));
        assert!(!glob("ex*s", "example"));
        let table: Table = "members = [\"examples/*\"]\nexclude = [\"examples/old\"]"
            .parse()
            .unwrap();
        let dir = Path::new("/w");
        assert!(member(dir, &table, Path::new("/w/examples/vault")));
        assert!(!member(dir, &table, Path::new("/w/examples/old")));
        assert!(!member(dir, &table, Path::new("/w/tools/cli")));
    }

    #[test]
    fn dependencies_the_port_does_not_name_are_left_with_a_note() {
        let dir = crate::sdk_dir::Staging::new(&std::env::temp_dir(), Path::new("")).unwrap();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"ledger\"\nedition = \"2024\"\n\n[dependencies]\nanchor-lang = \"0.31\"\nbytemuck = { version = \"1\", features = [\"derive\"] }\nborsh = \"1\"\npinocchio = \"0.11\"\n\n[features]\nidl-build = [\"anchor-lang/idl-build\", \"bytemuck/derive\"]\nwire = [\"borsh/std\"]\n",
        )
        .unwrap();
        let original = read_original(dir.path(), &|name| name == "borsh", &[]).unwrap();
        assert_eq!(original.name, "ledger");
        assert_eq!(original.edition, "2024");
        assert_eq!(original.dependencies, ["borsh = { version = \"1\" }"]);
        assert_eq!(
            original.features,
            ["idl-build = []", "wire = [\"borsh/std\"]"]
        );
        assert_eq!(
            original.notes,
            ["- `Cargo.toml`: `bytemuck` and `pinocchio` were not carried over: the port's source does not name them. Add a dependency back if the program needs it for a feature or a link alone"]
        );
        assert_eq!(listed(&["a".into()]), "`a`");
        assert_eq!(
            listed(&["a".into(), "b".into(), "c".into()]),
            "`a`, `b` and `c`"
        );
    }

    #[test]
    fn a_library_kind_the_port_leaves_out_is_noted() {
        let dir = crate::sdk_dir::Staging::new(&std::env::temp_dir(), Path::new("")).unwrap();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"kiln\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\", \"lib\"]\n",
        )
        .unwrap();
        let original = read_original(dir.path(), &|_| true, &[]).unwrap();
        assert_eq!(
            original.notes,
            ["- `Cargo.toml`: the original's `crate-type` listed `lib`. The port builds `cdylib` alone, so the release build keeps `-C lto`. Add `lib` back if another crate links this one"]
        );
        fs::write(
            dir.path().join("Cargo.toml"),
            "[package]\nname = \"kiln\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n",
        )
        .unwrap();
        assert!(read_original(dir.path(), &|_| true, &[])
            .unwrap()
            .notes
            .is_empty());
    }

    #[test]
    fn the_package_keeps_what_it_says_about_itself() {
        let dir = crate::sdk_dir::Staging::new(&std::env::temp_dir(), Path::new("")).unwrap();
        fs::write(
            dir.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\"programs/*\"]\n\n[workspace.package]\nversion = \"2.1.0\"\nauthors = [\"Ledger Team\"]\nlicense = \"MIT\"\n",
        )
        .unwrap();
        let root = dir.path().join("programs").join("ledger");
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"ledger\"\nversion.workspace = true\nedition = \"2021\"\nauthors.workspace = true\nlicense.workspace = true\nrepository.workspace = true\ndescription = \"Books\"\nreadme = \"README.md\"\nrust-version = \"1.70\"\n",
        )
        .unwrap();
        let original = read_original(&root, &|_| true, &[]).unwrap();
        assert_eq!(original.version, "\"2.1.0\"");
        assert_eq!(
            original.package[..3],
            [
                "authors = [\"Ledger Team\"]",
                "description = \"Books\"",
                "license = \"MIT\"",
            ]
        );
        assert_eq!(original.package.len(), 4, "{:?}", original.package);
        assert!(
            original.package[3].starts_with("readme = \"")
                && original.package[3].ends_with("programs/ledger/README.md\""),
            "{:?}",
            original.package
        );
        assert_eq!(
            original.notes,
            [
                "- `Cargo.toml`: the original's `rust-version` was not carried over: the Rust the port needs is Hopper's",
                "- `Cargo.toml`: `repository` comes from a workspace value the translator did not find, so the port leaves it out",
            ]
        );
        // A crate that says nothing about itself gets nothing said for it.
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"ledger\"\nedition = \"2021\"\n",
        )
        .unwrap();
        let bare = read_original(&root, &|_| true, &[]).unwrap();
        assert_eq!(bare.version, "\"0.1.0\"");
        assert!(bare.package.is_empty(), "{:?}", bare.package);
    }

    #[test]
    fn values_are_written_on_one_line() {
        let table: Table =
            "a = { version = \"1\", features = [\"x\", \"y\"], default-features = false }"
                .parse()
                .unwrap();
        assert_eq!(
            inline(&table["a"]),
            "{ default-features = false, features = [\"x\", \"y\"], version = \"1\" }"
        );
        assert_eq!(key("no-entrypoint"), "no-entrypoint");
        assert_eq!(key("a.b"), "\"a.b\"");
    }
}
