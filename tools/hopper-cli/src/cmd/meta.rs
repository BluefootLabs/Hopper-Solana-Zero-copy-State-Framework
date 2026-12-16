//! `hopper version`, `hopper completions`, `hopper tx simulate`,
//! `hopper tx submit`, `hopper manager accounts read`.
//!
//! Small-but-load-bearing polish commands. Grouped in one file so
//! they can share the RPC helper set without a new module each.

use std::fs;
use std::process;

/// `hopper version` - print the CLI build info.
pub fn cmd_version(_args: &[String]) {
    println!("hopper {}", env!("CARGO_PKG_VERSION"));
    println!("hopper-schema linked: {}", hopper_schema::MANIFEST_VERSION);
    if let Some(sha) = option_env!("HOPPER_GIT_SHA") {
        println!("git sha: {sha}");
    }
    // Rust toolchain + target triple, so bug reports carry enough
    // context. env!("TARGET") is not stable; we fall back to the
    // host triple baked by rustc.
    if let Some(t) = option_env!("TARGET") {
        println!("target : {t}");
    }
}

/// `hopper completions <shell>` - emit shell-completion script.
///
/// Shells: bash, zsh, fish, powershell. We hand-generate instead of
/// pulling clap-complete because the CLI is already hand-rolled and
/// the completion set is short enough to maintain here.
pub fn cmd_completions(args: &[String]) {
    let Some(shell) = args.first() else {
        print_completions_usage();
        process::exit(1);
    };
    match shell.as_str() {
        "bash" => print!("{}", BASH_COMPLETION),
        "zsh" => print!("{}", ZSH_COMPLETION),
        "fish" => print!("{}", FISH_COMPLETION),
        "powershell" | "pwsh" => print!("{}", POWERSHELL_COMPLETION),
        other => {
            eprintln!("unsupported shell: {other}");
            print_completions_usage();
            process::exit(1);
        }
    }
}

fn print_completions_usage() {
    eprintln!("Usage: hopper completions <bash | zsh | fish | powershell>");
    eprintln!();
    eprintln!("Emit a shell-completion script. Save it to your rc file or sourcing dir:");
    eprintln!("  bash  ->  hopper completions bash > /etc/bash_completion.d/hopper");
    eprintln!("  zsh   ->  hopper completions zsh  > \"${{fpath[1]}}/_hopper\"");
    eprintln!("  fish  ->  hopper completions fish > ~/.config/fish/completions/hopper.fish");
    eprintln!("  pwsh  ->  hopper completions powershell >> $PROFILE");
}

#[allow(dead_code)]
const TOP_LEVEL: &[&str] = &[
    "schema",
    "compile",
    "inspect",
    "explain",
    "client",
    "profile",
    "fetch",
    "init",
    "port",
    "build",
    "test",
    "deploy",
    "upgrade",
    "close",
    "buffers",
    "migrate",
    "dump",
    "verify",
    "audit-check",
    "solana-check",
    "keys",
    "config",
    "lint",
    "fuzz",
    "expand",
    "tx",
    "manager",
    "doctor",
    "actions",
    "mobile",
    "test-gen",
    "completions",
    "version",
    "help",
];

const BASH_COMPLETION: &str = r#"_hopper() {
    local cur prev words cword
    _init_completion || return
    if [ "$cword" -eq 1 ]; then
        COMPREPLY=($(compgen -W "schema compile inspect explain client profile fetch init port build test deploy upgrade close migrate dump verify audit-check solana-check keys config lint fuzz expand tx manager doctor actions mobile test-gen completions version help" -- "$cur"))
        return
    fi
    case "${words[1]}" in
        keys) COMPREPLY=($(compgen -W "new list print pda sync" -- "$cur")) ;;
        config) COMPREPLY=($(compgen -W "get set list reset path" -- "$cur")) ;;
        tx) COMPREPLY=($(compgen -W "explain simulate submit" -- "$cur")) ;;
        manager) COMPREPLY=($(compgen -W "fetch summary identify decode instruction layouts policies events fingerprints compat receipt explain diff simulate invoke crank accounts interactive" -- "$cur")) ;;
        profile) COMPREPLY=($(compgen -W "bench elf" -- "$cur")) ;;
        actions) COMPREPLY=($(compgen -W "gen" -- "$cur")) ;;
        mobile) COMPREPLY=($(compgen -W "gen" -- "$cur")) ;;
        test-gen) COMPREPLY=($(compgen -W "security" -- "$cur")) ;;
        fuzz) COMPREPLY=($(compgen -W "generate check run" -- "$cur")) ;;
        schema) COMPREPLY=($(compgen -W "export validate diff" -- "$cur")) ;;
        completions) COMPREPLY=($(compgen -W "bash zsh fish" -- "$cur")) ;;
    esac
}
complete -F _hopper hopper
"#;

const ZSH_COMPLETION: &str = r#"#compdef hopper
_hopper() {
    local -a commands
    commands=(
        'schema:manifest export/validate/diff'
        'compile:emit lowered Rust'
        'inspect:decode account bytes'
        'explain:narrate account/receipt/compat'
        'client:generate TypeScript/Kotlin/Python clients'
        'profile:bench or ELF flamegraph'
        'fetch:pull application-provisioned legacy manifest PDA'
        'init:scaffold a Hopper project'
        'port:scaffold an Anchor replacement'
        'build:compile (optionally --watch)'
        'test:run tests (optionally --watch)'
        'deploy:deploy an SBF artifact'
        'upgrade:upgrade a deployed program'
        'close:close a program or buffer account'
        'migrate:run a layout migration upgrade'
        'dump:disassemble .so'
        'verify:ABI fingerprint check'
        'audit-check:audit-readiness evidence gate'
        'solana-check:SBF crate shape gate'
        'keys:key + PDA helpers'
        'config:global config store'
        'lint:account-relationship checker'
        'fuzz:manifest-derived adversarial corpus'
        'expand:macro expansion'
        'tx:on-chain transaction helpers'
        'manager:on-chain introspection + invoke + crank'
        'doctor:environment sanity check'
        'actions:generate Solana Actions route scaffolds'
        'mobile:generate mobile binding stubs'
        'test-gen:generate test matrices'
        'completions:emit shell completions'
        'version:print CLI version info'
        'help:print top-level usage'
    )
    _describe -t commands 'hopper command' commands
}
_hopper
"#;

const FISH_COMPLETION: &str = r#"complete -c hopper -f
complete -c hopper -n '__fish_use_subcommand' -a 'schema' -d 'manifest export/validate/diff'
complete -c hopper -n '__fish_use_subcommand' -a 'compile' -d 'emit lowered Rust'
complete -c hopper -n '__fish_use_subcommand' -a 'inspect' -d 'decode account bytes'
complete -c hopper -n '__fish_use_subcommand' -a 'explain' -d 'narrate account/receipt/compat'
complete -c hopper -n '__fish_use_subcommand' -a 'client' -d 'generate TS/KT/PY clients'
complete -c hopper -n '__fish_use_subcommand' -a 'profile' -d 'bench or ELF flamegraph'
complete -c hopper -n '__fish_use_subcommand' -a 'fetch' -d 'pull application-provisioned legacy manifest PDA'
complete -c hopper -n '__fish_use_subcommand' -a 'port' -d 'scaffold an Anchor replacement'
complete -c hopper -n '__fish_use_subcommand' -a 'init' -d 'scaffold a Hopper project'
complete -c hopper -n '__fish_use_subcommand' -a 'build' -d 'compile (optionally --watch)'
complete -c hopper -n '__fish_use_subcommand' -a 'test' -d 'run tests (optionally --watch)'
complete -c hopper -n '__fish_use_subcommand' -a 'deploy' -d 'deploy an SBF artifact'
complete -c hopper -n '__fish_use_subcommand' -a 'upgrade' -d 'upgrade a deployed program'
complete -c hopper -n '__fish_use_subcommand' -a 'close' -d 'close a program or buffer account'
complete -c hopper -n '__fish_use_subcommand' -a 'migrate' -d 'run a layout migration upgrade'
complete -c hopper -n '__fish_use_subcommand' -a 'dump' -d 'disassemble .so'
complete -c hopper -n '__fish_use_subcommand' -a 'verify' -d 'ABI fingerprint check'
complete -c hopper -n '__fish_use_subcommand' -a 'audit-check' -d 'audit-readiness evidence gate'
complete -c hopper -n '__fish_use_subcommand' -a 'solana-check' -d 'SBF crate shape gate'
complete -c hopper -n '__fish_use_subcommand' -a 'keys' -d 'key + PDA helpers'
complete -c hopper -n '__fish_use_subcommand' -a 'config' -d 'global config store'
complete -c hopper -n '__fish_use_subcommand' -a 'lint' -d 'account-relationship checker'
complete -c hopper -n '__fish_use_subcommand' -a 'fuzz' -d 'manifest-derived adversarial corpus'
complete -c hopper -n '__fish_use_subcommand' -a 'expand' -d 'macro expansion'
complete -c hopper -n '__fish_use_subcommand' -a 'tx' -d 'on-chain transaction helpers'
complete -c hopper -n '__fish_use_subcommand' -a 'manager' -d 'on-chain introspection + invoke + crank'
complete -c hopper -n '__fish_use_subcommand' -a 'doctor' -d 'environment sanity check'
complete -c hopper -n '__fish_use_subcommand' -a 'actions' -d 'generate Solana Actions route scaffolds'
complete -c hopper -n '__fish_use_subcommand' -a 'mobile' -d 'generate mobile binding stubs'
complete -c hopper -n '__fish_use_subcommand' -a 'test-gen' -d 'generate test matrices'
complete -c hopper -n '__fish_use_subcommand' -a 'completions' -d 'emit shell completions'
complete -c hopper -n '__fish_use_subcommand' -a 'version' -d 'print CLI version info'
complete -c hopper -n '__fish_seen_subcommand_from keys' -a 'new list print pda sync'
"#;

const POWERSHELL_COMPLETION: &str = r#"Register-ArgumentCompleter -Native -CommandName hopper -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)

    $words = @($commandAst.CommandElements | ForEach-Object { $_.ToString() })
    $top = @('schema','compile','inspect','explain','client','profile','fetch','init','port','build','test','deploy','upgrade','close','migrate','dump','verify','audit-check','solana-check','keys','config','lint','fuzz','expand','tx','manager','doctor','actions','mobile','test-gen','completions','version','help')
    $nested = @{
        keys = @('new','list','print','pda','sync')
        config = @('get','set','list','reset','path')
        tx = @('explain','simulate','submit')
        manager = @('fetch','summary','identify','decode','instruction','layouts','policies','events','fingerprints','compat','receipt','explain','diff','simulate','invoke','crank','accounts','interactive')
        profile = @('bench','elf')
        actions = @('gen')
        mobile = @('gen')
        'test-gen' = @('security')
        fuzz = @('generate','check','run')
        schema = @('export','validate','diff')
        completions = @('bash','zsh','fish','powershell')
    }

    if ($words.Count -le 2) {
        $top | Where-Object { $_ -like "$wordToComplete*" } | ForEach-Object {
            [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
        }
        return
    }

    $cmd = $words[1]
    if ($nested.ContainsKey($cmd)) {
        $nested[$cmd] | Where-Object { $_ -like "$wordToComplete*" } | ForEach-Object {
            [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
        }
    }
}
"#;

/// `hopper tx simulate <tx-base64>` - simulate a pre-built tx.
///
/// Useful for tooling pipelines that build transactions elsewhere
/// and want Hopper's simulation output (CU + logs + err).
pub fn cmd_tx_simulate(args: &[String]) {
    tx_simulate_or_submit(args, false);
}

/// `hopper tx submit <tx-base64>` - submit a pre-built tx.
pub fn cmd_tx_submit(args: &[String]) {
    tx_simulate_or_submit(args, true);
}

fn tx_simulate_or_submit(args: &[String], send: bool) {
    use solana_client::rpc_client::RpcClient;
    use solana_client::rpc_config::RpcSimulateTransactionConfig;
    use solana_commitment_config::CommitmentConfig;
    use solana_transaction::Transaction;

    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h") {
        let verb = if send { "submit" } else { "simulate" };
        eprintln!("Usage: hopper tx {verb} <tx-base64> [--rpc <url>]");
        return;
    }
    let tx_b64 = &args[0];
    let mut rpc: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--rpc" => {
                i += 1;
                rpc = args.get(i).cloned();
            }
            other => {
                eprintln!("unknown flag: {other}");
                process::exit(1);
            }
        }
        i += 1;
    }
    let rpc_url = rpc.unwrap_or_else(|| crate::rpc::resolve_rpc_url(None));

    let bytes = match base64::Engine::decode(&base64::engine::general_purpose::STANDARD, tx_b64) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("base64 decode: {e}");
            process::exit(1);
        }
    };
    let tx: Transaction = match bincode::deserialize(&bytes) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("bincode decode (transaction): {e}");
            process::exit(1);
        }
    };
    let client = RpcClient::new_with_commitment(rpc_url.clone(), CommitmentConfig::confirmed());
    if send {
        match client.send_and_confirm_transaction(&tx) {
            Ok(sig) => {
                println!("signature: {sig}");
                println!("status   : confirmed");
            }
            Err(e) => {
                eprintln!("send_and_confirm: {e}");
                process::exit(1);
            }
        }
    } else {
        let cfg = RpcSimulateTransactionConfig {
            sig_verify: false,
            replace_recent_blockhash: true,
            commitment: Some(CommitmentConfig::processed()),
            ..Default::default()
        };
        match client.simulate_transaction_with_config(&tx, cfg) {
            Ok(res) => {
                if let Some(err) = res.value.err {
                    println!("simulation failed: {err:?}");
                } else {
                    println!("simulation: ok");
                }
                if let Some(cu) = res.value.units_consumed {
                    println!("units     : {cu}");
                }
                if let Some(logs) = res.value.logs {
                    println!("logs:");
                    for log in logs {
                        println!("  {log}");
                    }
                }
            }
            Err(e) => {
                eprintln!("simulate: {e}");
                process::exit(1);
            }
        }
    }
}

/// `hopper manager accounts read <pubkey>` - fetch, decode, print one
/// account against a manifest.
pub fn cmd_manager_accounts_read(args: &[String]) {
    if args.is_empty() || matches!(args[0].as_str(), "--help" | "-h") {
        eprintln!("Usage: hopper manager accounts read <pubkey> [--rpc <url>] [--manifest <path> | --program-id <id>]");
        return;
    }
    let pubkey = &args[0];
    let mut rpc: Option<String> = None;
    let mut manifest_path: Option<String> = None;
    let mut program_id: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--rpc" => {
                i += 1;
                rpc = args.get(i).cloned();
            }
            "--manifest" => {
                i += 1;
                manifest_path = args.get(i).cloned();
            }
            "--program-id" => {
                i += 1;
                program_id = args.get(i).cloned();
            }
            other => {
                eprintln!("unknown flag: {other}");
                process::exit(1);
            }
        }
        i += 1;
    }
    let rpc_url = rpc.unwrap_or_else(|| crate::rpc::resolve_rpc_url(None));
    let manifest_json = match manifest_path {
        Some(p) => match fs::read_to_string(&p) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("read {p}: {e}");
                process::exit(1);
            }
        },
        None => match program_id.as_deref() {
            Some(pid) => match super::manager_invoke::try_fetch_manifest(&rpc_url, pid) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("fetch manifest: {e}");
                    process::exit(1);
                }
            },
            None => {
                eprintln!("supply either --manifest <path> or --program-id <id>");
                process::exit(1);
            }
        },
    };
    let info = match crate::rpc::get_account_info(&rpc_url, pubkey) {
        Ok(Some(info)) => info,
        Ok(None) => {
            eprintln!("account {pubkey} does not exist");
            process::exit(1);
        }
        Err(e) => {
            eprintln!("get_account_info: {e}");
            process::exit(1);
        }
    };
    println!("pubkey   : {pubkey}");
    println!("owner    : {}", info.owner);
    println!("lamports : {}", info.lamports);
    println!("data len : {} bytes", info.data.len());
    if info.data.is_empty() {
        return;
    }
    let disc = info.data[0];
    let matched = account_layout(&manifest_json, &info.data);
    // An account with no header has no discriminator to print.
    let bare = matched
        .as_ref()
        .is_some_and(|(name, _)| layout_has_no_header(&manifest_json, name));
    if !bare {
        println!("disc     : 0x{:02x}", disc);
    }
    match matched {
        Some((name, fingerprint)) => {
            if bare {
                println!("layout   : {name} (no header)");
            } else {
                println!("layout   : {name}");
            }
            if let Some((version, id)) = fingerprint {
                println!("version  : {version}");
                println!("layout_id: {id}");
            }
        }
        None => println!("layout   : (no match in manifest for disc 0x{:02x})", disc),
    }
}

/// Whether the manifest's layout of this name stores no header: its
/// first field is the first byte of the account.
fn layout_has_no_header(manifest: &str, name: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(manifest)
        .ok()
        .and_then(|manifest| {
            manifest
                .get("layouts")?
                .as_array()?
                .iter()
                .find_map(|layout| {
                    (layout.get("name")?.as_str()? == name)
                        .then(|| layout.pointer("/fields/0/offset").and_then(|v| v.as_u64()))
                })
        })
        .flatten()
        == Some(0)
}

/// Seeded layouts share a discriminator. Compare each candidate at its own
/// fingerprint offset before assigning a name to the account. A layout
/// with no header is told by its exact length and, when it stores its
/// seeds, by the tag that closes it: it is the answer only when nothing
/// stored names another layout.
type AccountLayout = (String, Option<(u8, String)>);
fn account_layout(manifest: &str, data: &[u8]) -> Option<AccountLayout> {
    let disc = *data.first()?;
    let manifest: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let layouts = manifest.get("layouts")?.as_array()?;
    let mut fallback = None;
    let mut candidates = 0;
    let mut tagged = Vec::new();
    let mut untagged = Vec::new();
    for layout in layouts {
        let declared = layout.get("disc").and_then(|v| v.as_u64());
        let name = layout.get("name")?.as_str()?;
        let body = layout.pointer("/fields/0/offset").and_then(|v| v.as_u64());
        let expected = layout
            .get("layoutId")
            .or_else(|| layout.get("layout_id"))
            .and_then(|v| v.as_str());
        if body == Some(0) {
            let total = layout
                .get("totalSize")
                .or_else(|| layout.get("total_size"))
                .and_then(|v| v.as_u64());
            if total != Some(data.len() as u64) {
                continue;
            }
            let closes_with_tag = layout
                .get("fields")
                .and_then(|v| v.as_array())
                .and_then(|fields| fields.last())
                .and_then(|field| field.get("name"))
                .and_then(|v| v.as_str())
                == Some("tag");
            if declared == Some(0x5d) && closes_with_tag {
                let first = expected
                    .and_then(|id| id.get(..2))
                    .and_then(|byte| u8::from_str_radix(byte, 16).ok());
                if first.is_some_and(|byte| data.last() == Some(&(0x80 | (byte & 0x3f)))) {
                    tagged.push(name);
                }
            } else {
                untagged.push(name);
            }
            continue;
        }
        if body == Some(9) {
            // Byte zero packs the discriminator, version and epoch, or is
            // exactly the reserved byte of a layout that stores its seeds.
            let Some(bytes) = data.get(1..9) else {
                continue;
            };
            let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            let seeded = declared == Some(0x5d);
            let tag_fits = if seeded {
                disc == 0x5d
            } else {
                declared == Some(u64::from(disc & 7))
            };
            if tag_fits && expected.is_some_and(|stored| stored.eq_ignore_ascii_case(&id)) {
                // The reserved byte names version one.
                let version = if seeded { 1 } else { (disc >> 3) & 7 };
                return Some((name.to_owned(), Some((version, id))));
            }
            continue;
        }
        if declared != Some(u64::from(disc)) {
            continue;
        }
        candidates += 1;
        if body == Some(1) || expected.is_none() {
            fallback = Some((name.to_owned(), None));
            continue;
        }
        let offset = match body {
            Some(10) => 2,
            Some(11) => 3,
            _ => 4,
        };
        let Some(bytes) = data.get(offset..offset + 8) else {
            continue;
        };
        let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        if expected.is_some_and(|stored| stored.eq_ignore_ascii_case(&id)) {
            let version = if offset == 2 { data[1] & 0x3f } else { data[1] };
            return Some((name.to_owned(), Some((version, id))));
        }
    }
    if let [only] = tagged.as_slice() {
        return Some(((*only).to_owned(), None));
    }
    if candidates == 1 && fallback.is_some() {
        return fallback;
    }
    match (tagged.is_empty(), untagged.as_slice()) {
        (true, [only]) => Some(((*only).to_owned(), None)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::account_layout;

    #[test]
    fn seeded_accounts_use_their_manifest_offsets() {
        let manifest = r#"{"layouts":[
            {"name":"Older","disc":93,"layoutId":"0102030405060708","fields":[{"offset":16}]},
            {"name":"Packed","disc":93,"layoutId":"1122334455667788","fields":[{"offset":10}]},
            {"name":"Short","disc":93,"layoutId":"0807060504030201","fields":[{"offset":11}]}
        ]}"#;
        let packed = [93, 65, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 253];
        assert_eq!(
            account_layout(manifest, &packed),
            Some(("Packed".into(), Some((1, "1122334455667788".into()))))
        );
        let short = [93, 1, 1, 8, 7, 6, 5, 4, 3, 2, 1, 253];
        assert_eq!(account_layout(manifest, &short).unwrap().0, "Short");
        assert!(account_layout(manifest, &short[..10]).is_none());
        let older = [93, 1, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 1, 0, 0, 0];
        assert_eq!(account_layout(manifest, &older).unwrap().0, "Older");
        let mut damaged = short;
        damaged[3] ^= 1;
        assert!(account_layout(manifest, &damaged).is_none());
    }

    #[test]
    fn the_nine_byte_header_and_no_header_are_read_at_their_own_offsets() {
        let manifest = r#"{"layouts":[
            {"name":"Nine","disc":1,"layoutId":"0102030405060708","totalSize":18,"fields":[{"name":"count","offset":9}]},
            {"name":"NineSeeded","disc":93,"layoutId":"1122334455667788","totalSize":50,"fields":[{"name":"count","offset":9}]},
            {"name":"Bound","disc":1,"layoutId":"2122232425262728","totalSize":9,
             "fields":[{"name":"bump","offset":0},{"name":"count","offset":1}]},
            {"name":"Closed","disc":93,"layoutId":"e162636465666768","totalSize":11,
             "fields":[{"name":"count","offset":0},{"name":"slot","offset":8},{"name":"tag","offset":10}]}
        ]}"#;
        // Discriminator 1, version 1, epoch 1 in byte zero.
        let nine = [0x49, 1, 2, 3, 4, 5, 6, 7, 8, 250, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            account_layout(manifest, &nine),
            Some(("Nine".into(), Some((1, "0102030405060708".into()))))
        );
        let mut seeded = [0u8; 50];
        seeded[..9].copy_from_slice(&[0x5d, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
        assert_eq!(account_layout(manifest, &seeded).unwrap().0, "NineSeeded");
        // The epoch-zero spelling of the reserved byte is another account.
        seeded[0] = 0x1d;
        assert!(account_layout(manifest, &seeded).is_none());

        // Nine bytes with no header: only the length says so.
        assert_eq!(
            account_layout(manifest, &[254, 3, 0, 0, 0, 0, 0, 0, 0]),
            Some(("Bound".into(), None))
        );
        assert!(account_layout(manifest, &[254, 3, 0, 0, 0, 0, 0, 0]).is_none());
        // Eleven bytes that close with 0x80 | (0xe1 & 0x3f).
        let mut closed = [0u8; 11];
        closed[10] = 0xa1;
        assert_eq!(
            account_layout(manifest, &closed),
            Some(("Closed".into(), None))
        );
        closed[10] = 0xa0;
        assert!(account_layout(manifest, &closed).is_none());
        assert!(super::layout_has_no_header(manifest, "Closed"));
        assert!(!super::layout_has_no_header(manifest, "Nine"));
        assert!(!super::layout_has_no_header(manifest, "Missing"));
    }
}
