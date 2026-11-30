use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::io::{self, Read as _};
use std::path::PathBuf;
use std::process;

use hopper_topology::locks::{conflicting_accounts, ParsedAccount};
use hopper_topology::{commit_profile, solve, WorkloadProfile};
use serde::Deserialize;
mod hook_inputs;
mod index_fit;
mod index_route;
mod once_plan;
mod page_cost;

fn usage() {
    eprintln!("Usage:");
    eprintln!("  hopper-topology hook-inputs <execute-TLV.bin>");
    eprintln!("  hopper-topology solve <profile.json|-> [--out <plan.json>] [--compact]");
    eprintln!("  hopper-topology validate <profile.json|->");
    eprintln!("  hopper-topology call-footprint <plan.json|-> <program>=<manifest.json>...");
    eprintln!("  hopper-topology overlap <left-getTransaction.json> <right-getTransaction.json>");
    eprintln!("  hopper-topology once-plan <trace.json|->");
    eprintln!(
        "  hopper-topology index-route <manifest.json|-> <layout> <program> <namespace> <id>"
    );
    eprintln!("  hopper-topology index-plan <manifest.json> <layout> <trace.json>");
    eprintln!("  hopper-topology index-fit <layout> <field> <slots> <workload.json> [--placement]");
    eprintln!("  hopper-topology index-candidates <manifest.json|-> <layout> <program> <namespace> <max-pages> <id>...");
    eprintln!("  hopper-topology once-route <program> <book> <lanes> <nonce> [--folded]");
}

/// The account array in a jsonParsed RPC response already includes resolved ALT keys.
fn read_rpc_accounts(path: &str) -> Result<Vec<ParsedAccount>, String> {
    #[derive(Deserialize)]
    struct Response {
        result: TransactionResult,
    }
    #[derive(Deserialize)]
    struct TransactionResult {
        transaction: Transaction,
    }
    #[derive(Deserialize)]
    struct Transaction {
        message: Message,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Message {
        account_keys: Vec<ParsedAccount>,
    }
    let response: Response = serde_json::from_str(&read_input(path)?).map_err(|e| {
        format!("{path}: expected a getTransaction response with jsonParsed encoding: {e}")
    })?;
    Ok(response.result.transaction.message.account_keys)
}

fn read_input(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut input = String::new();
        io::stdin()
            .read_to_string(&mut input)
            .map_err(|error| format!("read stdin: {error}"))?;
        Ok(input)
    } else {
        fs::read_to_string(path).map_err(|error| format!("read {path}: {error}"))
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        usage();
        return Ok(());
    }
    let command = args[0].as_str();
    if command == "index-fit" {
        let [_, layout, field, slots, file, options @ ..] = &args[..] else {
            return Err("index-fit requires layout, field, slots and a workload file".into());
        };
        let slots = slots.parse().map_err(|_| "invalid slot count")?;
        let report = index_fit::fit(layout, field, slots, &read_input(file)?)?;
        let output = match options {
            [] => serde_json::to_string_pretty(&report),
            [flag] if flag == "--placement" => serde_json::to_string_pretty(&report.placement),
            _ => return Err("index-fit accepts only --placement".into()),
        };
        println!("{}", output.map_err(|e| e.to_string())?);
        return Ok(());
    }
    if command == "hook-inputs" {
        let [_, path] = &args[..] else {
            return Err("hook-inputs requires one raw transfer-hook TLV account-data file".into());
        };
        let data = fs::read(path).map_err(|e| format!("read {path}: {e}"))?;
        println!("{}", hook_inputs::analyze(&data)?);
        return Ok(());
    }
    if command == "call-footprint" {
        let [_, plan, files @ ..] = &args[..] else {
            return Err("missing call plan".into());
        };
        let mut manifests = BTreeMap::new();
        for arg in files {
            let (program, path) = arg
                .split_once('=')
                .ok_or("expected <program>=<manifest.json>")?;
            let key = program
                .parse()
                .map_err(|_| format!("invalid program key {program}"))?;
            let json =
                fs::read_to_string(path).map_err(|e| format!("read manifest {path}: {e}"))?;
            if manifests.insert(key, json).is_some() {
                return Err(format!("multiple manifests supplied for {program}"));
            }
        }
        let footprint = hopper_topology::footprint::plan(&read_input(plan)?, &manifests)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&footprint).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    if command == "index-candidates" {
        let [_, manifest, layout, program, namespace, budget, ids @ ..] = &args[..] else {
            return Err("index-candidates requires a manifest, layout, program, namespace, page budget and possible IDs".into());
        };
        println!(
            "{}",
            index_route::candidates(
                &read_input(manifest)?,
                layout,
                program,
                namespace,
                budget,
                ids
            )?
        );
        return Ok(());
    }
    if command == "index-plan" {
        let [_, manifest, layout, trace] = &args[..] else {
            return Err("index-plan requires a manifest, layout and trace".into());
        };
        if manifest == "-" && trace == "-" {
            return Err("only one input may be stdin".into());
        }
        println!(
            "{}",
            index_route::plan(&read_input(manifest)?, layout, &read_input(trace)?)?
        );
        return Ok(());
    }
    if command == "index-route" {
        let [_, manifest, layout, program, namespace, id] = &args[..] else {
            return Err("index-route requires manifest, layout, program, namespace and id".into());
        };
        println!(
            "{}",
            index_route::route(&read_input(manifest)?, layout, program, namespace, id)?
        );
        return Ok(());
    }
    if command == "once-route" {
        let [_, program, book, lanes, nonce, options @ ..] = &args[..] else {
            return Err("once-route requires program, book, lane count and nonce".into());
        };
        let placement = match options {
            [] => once_plan::Placement::Striped,
            [flag] if flag == "--folded" => once_plan::Placement::Folded,
            _ => return Err("once-route accepts only the optional --folded flag".into()),
        };
        println!(
            "{}",
            once_plan::route(program, book, lanes, nonce, placement)?
        );
        return Ok(());
    }
    if command == "once-plan" {
        if args.len() != 2 {
            return Err("once-plan requires one trace file or stdin".into());
        }
        println!("{}", once_plan::plan(&read_input(&args[1])?)?);
        return Ok(());
    }
    if command == "overlap" {
        if args.len() != 3 || (args[1] == "-" && args[2] == "-") {
            return Err("overlap requires two RPC response paths; at most one can be stdin".into());
        }
        let left = read_rpc_accounts(&args[1])?;
        let right = read_rpc_accounts(&args[2])?;
        let overlap = conflicting_accounts(&left, &right)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&overlap).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    let Some(path) = args.get(1) else {
        usage();
        return Err("missing profile JSON path".to_string());
    };
    let json = read_input(path)?;
    let profile: WorkloadProfile = serde_json::from_str(&json)
        .map_err(|error| format!("strict profile JSON decode failed: {error}"))?;

    match command {
        "validate" => {
            if args.len() != 2 {
                return Err("validate accepts exactly one profile path".to_string());
            }
            let commitment = commit_profile(&profile).map_err(|error| error.to_string())?;
            println!("{commitment}");
            Ok(())
        }
        "solve" => {
            let mut out: Option<PathBuf> = None;
            let mut compact = false;
            let mut index = 2usize;
            while index < args.len() {
                match args[index].as_str() {
                    "--compact" => {
                        compact = true;
                        index += 1;
                    }
                    "--out" => {
                        let value = args.get(index + 1).ok_or("--out requires a path")?;
                        out = Some(PathBuf::from(value));
                        index += 2;
                    }
                    other => return Err(format!("unknown solve argument `{other}`")),
                }
            }
            let plan = solve(profile).map_err(|error| error.to_string())?;
            let rendered = if compact {
                serde_json::to_string(&plan)
            } else {
                serde_json::to_string_pretty(&plan)
            }
            .map_err(|error| format!("serialize plan JSON: {error}"))?;
            if let Some(path) = out {
                fs::write(&path, rendered)
                    .map_err(|error| format!("write {}: {error}", path.display()))?;
            } else {
                println!("{rendered}");
            }
            Ok(())
        }
        other => {
            usage();
            Err(format!("unknown command `{other}`"))
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("hopper-topology: {error}");
        process::exit(2);
    }
}
