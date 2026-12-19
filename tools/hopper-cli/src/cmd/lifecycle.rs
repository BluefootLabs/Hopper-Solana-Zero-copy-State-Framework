use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{self, Command};

use crate::cmd::cluster::ClusterArgs;
use crate::cmd::feature_gate::{self, GateStatus, SIMD_0500_GATE};
use crate::config::{GlobalConfig, HopperToml};
use crate::workspace;
use solana_client::rpc_client::RpcClient;
use solana_commitment_config::CommitmentConfig;
use toml::Value;

const TEMPLATE_CHOICES: &str = "minimal | nft-mint | token-2022-vault | defi-vault | quasar-port";
const UPGRADEABLE_PROGRAM_ACCOUNT_LEN: usize = 36;
const PROGRAMDATA_METADATA_LEN: usize = 45;
const BUFFER_METADATA_LEN: usize = 37;
const MAX_PERMITTED_ACCOUNT_DATA_LEN: usize = 10 * 1024 * 1024;

/// Project template. Picked interactively or via `--template <name>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Minimal,
    NftMint,
    Token2022Vault,
    DefiVault,
    QuasarPort,
}

impl Template {
    fn name(&self) -> &'static str {
        match self {
            Template::Minimal => "minimal",
            Template::NftMint => "nft-mint",
            Template::Token2022Vault => "token-2022-vault",
            Template::DefiVault => "defi-vault",
            Template::QuasarPort => "quasar-port",
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Template::Minimal => "Minimal - single Config layout, one initialize handler",
            Template::NftMint => {
                "NFT mint - Metaplex CreateMetadataAccountV3 + CreateMasterEditionV3 (1-of-1)"
            }
            Template::Token2022Vault => {
                "Token-2022 vault - extension-aware mint validation + vault state"
            }
            Template::DefiVault => {
                "DeFi vault - segment-safe authority + balance pattern with PDA verification"
            }
            Template::QuasarPort => {
                "Bounded tail port - vault + multisig dynamic String/Vec tail in one scaffold"
            }
        }
    }

    fn from_name(s: &str) -> Option<Self> {
        match s {
            "minimal" => Some(Template::Minimal),
            "nft-mint" | "nft" => Some(Template::NftMint),
            "token-2022-vault" | "t22-vault" | "t22" => Some(Template::Token2022Vault),
            "defi-vault" | "vault" => Some(Template::DefiVault),
            "quasar-port" | "quasar" | "quasar-migration" => Some(Template::QuasarPort),
            _ => None,
        }
    }

    /// Cargo features to enable on the `hopper` dependency for this template.
    fn cargo_features(&self) -> &'static str {
        match self {
            Template::NftMint => "\"proc-macros\", \"metaplex\"",
            _ => "\"proc-macros\"",
        }
    }
}

/// Git policy after scaffolding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitPolicy {
    Commit,
    Init,
    Skip,
}

impl GitPolicy {
    fn from_name(s: &str) -> Self {
        match s {
            "commit" => GitPolicy::Commit,
            "init" => GitPolicy::Init,
            "skip" => GitPolicy::Skip,
            _ => GitPolicy::Commit,
        }
    }
    fn name(&self) -> &'static str {
        match self {
            GitPolicy::Commit => "commit",
            GitPolicy::Init => "init",
            GitPolicy::Skip => "skip",
        }
    }
}

/// Plan resolved from CLI flags, the wizard, or a mix of both.
#[derive(Debug, Clone)]
struct ScaffoldPlan {
    destination: PathBuf,
    crate_name: String,
    template: Template,
    toolchain: String,
    testing: String,
    backend: String,
    local_path: Option<String>,
    git: GitPolicy,
    force: bool,
}

pub fn cmd_init(args: &[String]) {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_init_usage();
        return;
    }

    let mut destination = None;
    let mut crate_name = None;
    let mut local_path = None;
    let mut template_flag: Option<Template> = None;
    let mut force = false;
    let mut yes = false;
    let mut interactive_flag = false;
    let mut no_git = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--name" => {
                if i + 1 >= args.len() {
                    eprintln!("--name requires a crate name");
                    process::exit(1);
                }
                crate_name = Some(args[i + 1].clone());
                i += 2;
            }
            "--local-path" => {
                if i + 1 >= args.len() {
                    eprintln!("--local-path requires a path");
                    process::exit(1);
                }
                local_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--template" | "-t" => {
                if i + 1 >= args.len() {
                    eprintln!("--template requires a value ({TEMPLATE_CHOICES})");
                    process::exit(1);
                }
                let value = &args[i + 1];
                template_flag = Some(Template::from_name(value).unwrap_or_else(|| {
                    eprintln!("Unknown template `{value}`. Try: minimal, nft-mint, token-2022-vault, defi-vault, quasar-port");
                    process::exit(1);
                }));
                i += 2;
            }
            "--force" => {
                force = true;
                i += 1;
            }
            "--yes" | "-y" => {
                yes = true;
                i += 1;
            }
            "--interactive" => {
                interactive_flag = true;
                i += 1;
            }
            "--no-git" => {
                no_git = true;
                i += 1;
            }
            other if other.starts_with('-') => {
                eprintln!("Unknown init flag: {other}");
                process::exit(1);
            }
            other => {
                if destination.is_some() {
                    eprintln!("Unexpected extra init argument: {other}");
                    process::exit(1);
                }
                destination = Some(PathBuf::from(other));
                i += 1;
            }
        }
    }

    // Decide whether to run the wizard. Bare `hopper init` (no path,
    // no -y) drops into prompts. `hopper init <path>` skips them and
    // uses saved defaults. `--interactive` forces the wizard even when
    // a path is supplied.
    let wizard_mode = interactive_flag || (destination.is_none() && !yes);

    let plan = if wizard_mode {
        match run_init_wizard(
            destination.clone(),
            crate_name.clone(),
            template_flag,
            no_git,
        ) {
            Ok(plan) => plan,
            Err(err) => {
                eprintln!("hopper init wizard cancelled: {err}");
                process::exit(1);
            }
        }
    } else {
        let destination = destination.unwrap_or_else(|| {
            eprintln!("Missing required <path> for `hopper init <path>`. Run `hopper init` (no path) for the interactive wizard.");
            process::exit(1);
        });
        let inferred_name = crate_name.unwrap_or_else(|| infer_crate_name(&destination));
        let crate_name = normalize_crate_name(&inferred_name);
        if crate_name.is_empty() {
            eprintln!(
                "Could not infer a valid Rust crate name from {}",
                destination.display()
            );
            process::exit(1);
        }
        let global = GlobalConfig::load();
        let template = template_flag
            .or_else(|| Template::from_name(&global.defaults.template))
            .unwrap_or(Template::Minimal);
        ScaffoldPlan {
            destination,
            crate_name,
            template,
            toolchain: global.defaults.toolchain.clone(),
            testing: global.defaults.testing.clone(),
            backend: global.defaults.backend.clone(),
            local_path,
            git: if no_git {
                GitPolicy::Skip
            } else {
                GitPolicy::from_name(&global.defaults.git)
            },
            force,
        }
    };

    if let Err(err) = execute_scaffold(&plan) {
        eprintln!("hopper init failed: {err}");
        process::exit(1);
    }

    // Persist the wizard's choices as the next-run default. Disable
    // the opening animation on the saved defaults so the second run
    // is silent - power users running `hopper init` repeatedly during
    // plugin development don't get the bounce every time. They can
    // re-enable with `hopper config set ui.animation true` (or by
    // editing `~/.hopper/wizard.toml`).
    if wizard_mode {
        let mut global = GlobalConfig::load();
        global.defaults.template = plan.template.name().to_string();
        global.defaults.toolchain = plan.toolchain.clone();
        global.defaults.testing = plan.testing.clone();
        global.defaults.backend = plan.backend.clone();
        global.defaults.git = plan.git.name().to_string();
        global.ui.animation = false;
        if let Err(err) = global.save() {
            eprintln!("warning: could not save wizard defaults: {err}");
        }
    }

    println!();
    println!(
        "{}  {} {}",
        crate::style::success("Initialized"),
        crate::style::bold(&plan.crate_name),
        crate::style::dim(&format!("at {}", plan.destination.display()))
    );
    println!();
    println!(
        "  {} {}",
        crate::style::dim("Template:"),
        plan.template.label()
    );
    println!("  {} {}", crate::style::dim("Backend: "), plan.backend);
    println!("  {} {}", crate::style::dim("Testing: "), plan.testing);
    println!();
    println!("  {}", crate::style::dim("Next steps:"));
    if plan.destination != Path::new(".") {
        println!(
            "    {} {}",
            crate::style::step(""),
            crate::style::bold(&format!("cd {}", plan.destination.display()))
        );
    }
    println!(
        "    {} {}  {}",
        crate::style::step(""),
        crate::style::bold("hopper build --host"),
        crate::style::dim("# host typecheck")
    );
    println!(
        "    {} {}",
        crate::style::step(""),
        crate::style::bold("hopper test")
    );
    println!(
        "    {} {}  {}",
        crate::style::step(""),
        crate::style::bold("hopper build"),
        crate::style::dim("# SBF build")
    );
    println!();
}

fn run_init_wizard(
    destination_hint: Option<PathBuf>,
    name_hint: Option<String>,
    template_hint: Option<Template>,
    no_git_flag: bool,
) -> Result<ScaffoldPlan, String> {
    use dialoguer::{Confirm, Input, Select};

    let theme = dialoguer::theme::ColorfulTheme::default();
    let global = GlobalConfig::load();

    // Animated leap-reveal opens the wizard on the first interactive
    // run; falls through to a plain header on subsequent runs (the
    // wizard flips `ui.animation` to false in the saved defaults
    // after a successful init) or when stdout isn't a TTY. Both
    // behaviours are owned inside `cmd::banner::print_banner`.
    crate::cmd::banner::print_banner(global.ui.animation);

    println!(
        "  {} {}",
        crate::style::dim("Run with"),
        crate::style::bold("--yes")
    );
    println!(
        "  {} {}",
        crate::style::dim("next time to skip these prompts. Saved at"),
        crate::style::dim(&GlobalConfig::path().display().to_string()),
    );
    println!();

    // 1. Project name + destination.
    let default_name = name_hint
        .clone()
        .or_else(|| {
            destination_hint
                .as_ref()
                .map(|p| infer_crate_name(p))
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "my-program".to_string());

    let project_name: String = Input::with_theme(&theme)
        .with_prompt("Project name")
        .default(default_name.clone())
        .interact_text()
        .map_err(|e| e.to_string())?;

    let crate_name = normalize_crate_name(&project_name);
    if crate_name.is_empty() {
        return Err("project name does not produce a valid Rust crate name".into());
    }

    let destination = destination_hint.unwrap_or_else(|| PathBuf::from(&project_name));

    // 2. Template.
    let templates = [
        Template::Minimal,
        Template::NftMint,
        Template::Token2022Vault,
        Template::DefiVault,
        Template::QuasarPort,
    ];
    let labels: Vec<&str> = templates.iter().map(|t| t.label()).collect();
    let default_template_idx = template_hint
        .or_else(|| Template::from_name(&global.defaults.template))
        .and_then(|t| templates.iter().position(|x| x == &t))
        .unwrap_or(0);
    let template_idx = Select::with_theme(&theme)
        .with_prompt("Template")
        .items(&labels)
        .default(default_template_idx)
        .interact()
        .map_err(|e| e.to_string())?;
    let template = templates[template_idx];

    // 3. Testing framework.
    let testing_options = ["hopper-svm", "mollusk", "solana-test-validator", "none"];
    let default_testing_idx = testing_options
        .iter()
        .position(|x| *x == global.defaults.testing.as_str())
        .unwrap_or(0);
    let testing_idx = Select::with_theme(&theme)
        .with_prompt("Testing framework")
        .items(&testing_options)
        .default(default_testing_idx)
        .interact()
        .map_err(|e| e.to_string())?;
    let testing = testing_options[testing_idx].to_string();

    // 4. Git policy.
    let git_options = [
        "commit - git init + initial commit",
        "init - git init only, no commit",
        "skip - no git",
    ];
    let default_git_idx = match global.defaults.git.as_str() {
        "init" => 1,
        "skip" => 2,
        _ => 0,
    };
    let git = if no_git_flag {
        GitPolicy::Skip
    } else {
        let git_idx = Select::with_theme(&theme)
            .with_prompt("Git setup")
            .items(&git_options)
            .default(default_git_idx)
            .interact()
            .map_err(|e| e.to_string())?;
        match git_idx {
            0 => GitPolicy::Commit,
            1 => GitPolicy::Init,
            _ => GitPolicy::Skip,
        }
    };

    // 5. Confirm.
    println!();
    println!(" Path:     {}", destination.display());
    println!(" Crate:    {crate_name}");
    println!(" Template: {}", template.label());
    println!(" Testing:  {testing}");
    println!(" Git:      {}", git.name());
    println!();
    let confirmed = Confirm::with_theme(&theme)
        .with_prompt("Scaffold?")
        .default(true)
        .interact()
        .map_err(|e| e.to_string())?;
    if !confirmed {
        return Err("user declined".into());
    }

    Ok(ScaffoldPlan {
        destination,
        crate_name,
        template,
        toolchain: global.defaults.toolchain.clone(),
        testing,
        backend: global.defaults.backend.clone(),
        local_path: None,
        git,
        force: false,
    })
}

fn execute_scaffold(plan: &ScaffoldPlan) -> Result<(), String> {
    scaffold_project(plan)?;
    if !matches!(plan.git, GitPolicy::Skip) {
        if let Err(err) = run_git_init(&plan.destination, plan.git) {
            eprintln!("warning: git setup skipped: {err}");
        }
    }
    Ok(())
}

fn run_git_init(destination: &Path, policy: GitPolicy) -> Result<(), String> {
    let init_status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(destination)
        .status()
        .map_err(|err| format!("failed to launch `git init`: {err}"))?;
    if !init_status.success() {
        return Err("`git init` exited with a non-zero status".into());
    }
    if matches!(policy, GitPolicy::Commit) {
        let _ = Command::new("git")
            .args(["add", "."])
            .current_dir(destination)
            .status();
        let _ = Command::new("git")
            .args(["commit", "-q", "-m", "Initial Hopper scaffold"])
            .current_dir(destination)
            .status();
    }
    Ok(())
}

pub fn cmd_build(args: &[String]) {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_build_usage();
        return;
    }

    let cwd = workspace::current_dir().unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let project_root = workspace::find_project_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let workspace_root = workspace::find_workspace_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });

    let mut use_host = false;
    let mut lint = true;
    let mut cargo_args: Vec<String> = Vec::new();
    for arg in args {
        if arg == "--host" {
            use_host = true;
        } else if arg == "--sbf" {
            use_host = false;
        } else if arg == "--no-lint" {
            lint = false;
        } else {
            cargo_args.push(arg.clone());
        }
    }
    let watch_mode = crate::cmd::watch::extract_watch_flag(&mut cargo_args);

    let run_once = {
        let project_root = project_root.clone();
        let workspace_root = workspace_root.clone();
        let cargo_args = cargo_args.clone();
        move || {
            if use_host {
                let mut command_args = vec!["build".to_string()];
                command_args.extend(cargo_args.iter().cloned());
                run_cargo_command(&project_root, &command_args);
            } else {
                // Snapshot pre-build artefact sizes so we can report a
                // delta on the SBF path. Quasar prints something like
                // "✔ Build complete in 1.2s (56.6 KB, -1.2 KB)";
                // Hopper does the same (size only, since we don't
                // reach inside cargo's wall-clock yet).
                let deploy_dir = workspace_root.join("target").join("deploy");
                let before = snapshot_so_sizes(&deploy_dir);
                match normalize_sbf_build_args(&project_root, &workspace_root, &cargo_args) {
                    Ok(command_args) => run_cargo_command(&workspace_root, &command_args),
                    Err(err) => {
                        eprintln!("hopper build failed: {err}");
                        if !watch_mode {
                            process::exit(1);
                        }
                        return;
                    }
                }
                let after = snapshot_so_sizes(&deploy_dir);
                report_size_delta(&before, &after);
                // The source lints ride along with every SBF build, so a
                // signer nobody compares with anything is seen without a
                // second command. They report and never fail the build.
                if lint {
                    let findings = crate::cmd::lint::build_findings(&project_root);
                    if !findings.is_empty() {
                        eprintln!();
                        for line in &findings {
                            eprintln!("{line}");
                        }
                        eprintln!(
                            "hopper lint: {} finding(s). Run `hopper lint` for the full report, or build with `--no-lint` to skip this pass.",
                            findings.len()
                        );
                    }
                }
            }
        }
    };

    if watch_mode {
        crate::cmd::watch::watch(&project_root, run_once);
    } else {
        run_once();
    }
}

pub fn cmd_test(args: &[String]) {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_test_usage();
        return;
    }

    let cwd = workspace::current_dir().unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let project_root = workspace::find_project_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });

    let mut passthrough: Vec<String> = args.to_vec();
    let watch_mode = crate::cmd::watch::extract_watch_flag(&mut passthrough);

    let run_once = {
        let project_root = project_root.clone();
        let passthrough = passthrough.clone();
        move || {
            let mut command_args = vec!["test".to_string()];
            command_args.extend(passthrough.iter().cloned());
            run_cargo_command(&project_root, &command_args);
        }
    };

    if watch_mode {
        crate::cmd::watch::watch(&project_root, run_once);
    } else {
        run_once();
    }
}

pub fn cmd_deploy(args: &[String]) {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_deploy_usage();
        return;
    }

    let cwd = workspace::current_dir().unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let project_root = workspace::find_project_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let workspace_root = workspace::find_workspace_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });

    let (common, mut rest) = parse_lifecycle_args(args).unwrap_or_else(|err| {
        eprintln!("hopper deploy failed: {err}");
        process::exit(1);
    });
    let dry_run_count = take_bare_flags(&mut rest, &["--dry-run"]);
    if dry_run_count > 1 {
        eprintln!("hopper deploy failed: --dry-run may only be passed once");
        process::exit(1);
    }
    let dry_run = dry_run_count == 1;
    let cluster = crate::cmd::cluster::parse_cluster_args(&rest).unwrap_or_else(|err| {
        eprintln!("hopper deploy failed: {err}");
        process::exit(1);
    });

    if !common.no_build {
        build_sbf(&project_root, &workspace_root, common.package.as_deref());
    }

    let artifact = resolve_sbf_artifact(&project_root, &workspace_root, common.package.as_deref())
        .unwrap_or_else(|err| {
            eprintln!("hopper deploy failed: {err}");
            process::exit(1);
        });
    check_artifact_format(&artifact, &cluster).unwrap_or_else(|err| {
        eprintln!("hopper deploy failed: {err}");
        process::exit(1);
    });

    if dry_run {
        let artifact_len = fs::metadata(&artifact)
            .and_then(|metadata| usize::try_from(metadata.len()).map_err(std::io::Error::other))
            .unwrap_or_else(|err| {
                eprintln!(
                    "hopper deploy failed: could not read {}: {err}",
                    artifact.display()
                );
                process::exit(1);
            });
        let max_len =
            parse_deploy_max_len(&cluster.passthrough, artifact_len).unwrap_or_else(|err| {
                eprintln!("hopper deploy failed: {err}");
                process::exit(1);
            });
        let sizes = DeployAllocationSizes::new(artifact_len, max_len).unwrap_or_else(|err| {
            eprintln!("hopper deploy failed: {err}");
            process::exit(1);
        });
        let quote = fetch_deploy_cost_quote(&cluster.url, cluster.commitment.as_deref(), sizes)
            .unwrap_or_else(|err| {
                eprintln!("hopper deploy failed: {err}");
                process::exit(1);
            });
        print_deploy_cost_quote(&cluster, &artifact, quote).unwrap_or_else(|err| {
            eprintln!("hopper deploy failed: {err}");
            process::exit(1);
        });
        return;
    }

    cluster.confirm_destructive("deploy a program", &cluster.label);

    eprintln!(
        "hopper deploy -> cluster {} ({})",
        cluster.label,
        cluster.display_url()
    );

    let mut command_args = vec![
        "program".to_string(),
        "deploy".to_string(),
        artifact.display().to_string(),
    ];
    let passthrough = &cluster.passthrough;
    if !passthrough.iter().any(|arg| arg == "--use-rpc") {
        command_args.push("--use-rpc".to_string());
    }
    command_args.extend(cluster.solana_flags());
    command_args.extend(passthrough.iter().cloned());
    run_external_command("solana", &workspace_root, &command_args);
}

/// The sBPF version an ELF declares. The loader reads it from `e_flags`,
/// the 32-bit field at byte 48 of a 64-bit header, and from nowhere else.
/// `None` for bytes that are not a little-endian 64-bit ELF.
fn elf_sbpf_version(bytes: &[u8]) -> Option<u32> {
    if bytes.get(..6)? != [0x7f, b'E', b'L', b'F', 2, 1] {
        return None;
    }
    Some(u32::from_le_bytes(bytes.get(48..52)?.try_into().ok()?))
}

/// Why the cluster's loader would turn this artifact away, when it would.
/// Once SIMD-0500 is active the loader refuses sBPF v0, v1 and v2 for a new
/// program and for an upgrade alike.
fn format_refusal(version: u32, restriction: &GateStatus, cluster: &str) -> Option<String> {
    match restriction {
        GateStatus::Active(slot) if version < 3 => Some(format!(
            "the artifact is built as sBPF v{version}. {cluster} has refused sBPF v0, v1 and v2 \
             for a new program or an upgrade since slot {slot} (SIMD-0500). Build it as sBPF v3 \
             with `hopper build --arch v3`, then run this command again with `--no-build`"
        )),
        _ => None,
    }
}

/// Refuse, before anything is uploaded, an artifact the target cluster's
/// loader would turn away at the last step. Solana CLI releases before
/// 4.5.0 upload the whole buffer first.
fn check_artifact_format(artifact: &Path, cluster: &ClusterArgs) -> Result<(), String> {
    let bytes = fs::read(artifact)
        .map_err(|err| format!("could not read {}: {err}", artifact.display()))?;
    let Some(version) = elf_sbpf_version(&bytes) else {
        return Ok(());
    };
    if version >= 3 {
        return Ok(());
    }
    // One read of one feature account. A cluster that does not answer is
    // left to the deploy itself, which needs the same endpoint.
    match feature_gate::gate_status(&cluster.url, "SIMD-0500", SIMD_0500_GATE) {
        Ok(status) => match format_refusal(version, &status, &cluster.label) {
            Some(reason) => Err(reason),
            None => Ok(()),
        },
        Err(err) => {
            eprintln!(
                "note: the artifact is sBPF v{version} and the SIMD-0500 feature account \
                 could not be read ({err}); continuing"
            );
            Ok(())
        }
    }
}

/// `hopper upgrade`, redeploy the current SBF program against an
/// existing program id using the BPF Loader Upgradeable upgrade path.
pub fn cmd_upgrade(args: &[String]) {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_upgrade_usage();
        return;
    }

    let cwd = workspace::current_dir().unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let project_root = workspace::find_project_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let workspace_root = workspace::find_workspace_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });

    let (common, mut rest) = parse_lifecycle_args(args).unwrap_or_else(|err| {
        eprintln!("hopper upgrade failed: {err}");
        process::exit(1);
    });

    // `--program-id <path|pubkey>` is required for an upgrade.
    let program_id = take_flag_value(&mut rest, &["--program-id"]).unwrap_or_else(|| {
        eprintln!("hopper upgrade failed: --program-id <path|pubkey> is required");
        process::exit(1);
    });

    let cluster = crate::cmd::cluster::parse_cluster_args(&rest).unwrap_or_else(|err| {
        eprintln!("hopper upgrade failed: {err}");
        process::exit(1);
    });

    if !common.no_build {
        build_sbf(&project_root, &workspace_root, common.package.as_deref());
    }
    let artifact = resolve_sbf_artifact(&project_root, &workspace_root, common.package.as_deref())
        .unwrap_or_else(|err| {
            eprintln!("hopper upgrade failed: {err}");
            process::exit(1);
        });
    check_artifact_format(&artifact, &cluster).unwrap_or_else(|err| {
        eprintln!("hopper upgrade failed: {err}");
        process::exit(1);
    });

    cluster.confirm_destructive("upgrade a program", &program_id);

    eprintln!(
        "hopper upgrade -> program {} on cluster {} ({})",
        program_id,
        cluster.label,
        cluster.display_url()
    );

    let mut command_args = vec![
        "program".to_string(),
        "deploy".to_string(),
        artifact.display().to_string(),
        "--program-id".to_string(),
        program_id,
    ];
    if !cluster.passthrough.iter().any(|arg| arg == "--use-rpc") {
        command_args.push("--use-rpc".to_string());
    }
    command_args.extend(cluster.solana_flags());
    command_args.extend(cluster.passthrough.iter().cloned());
    run_external_command("solana", &workspace_root, &command_args);
}

/// `hopper close`, close an upgradeable program or buffer, reclaiming
/// its rent. Always prompts for confirmation (any cluster) because the
/// program id becomes permanently unusable.
pub fn cmd_close(args: &[String]) {
    if args.is_empty() || args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_close_usage();
        return;
    }

    let cwd = workspace::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let workspace_root = workspace::find_workspace_root(&cwd).unwrap_or(cwd);

    let mut rest = args.to_vec();
    let target = parse_close_target(&mut rest).unwrap_or_else(|err| {
        eprintln!("hopper close failed: {err}");
        process::exit(1);
    });

    let cluster = crate::cmd::cluster::parse_cluster_args(&rest).unwrap_or_else(|err| {
        eprintln!("hopper close failed: {err}");
        process::exit(1);
    });

    let label = target.label();

    // close is irreversible everywhere, so always confirm unless --yes.
    if !cluster.yes {
        eprint!(
            "About to close {label} on {}. This is irreversible. Type 'yes' to continue: ",
            cluster.label
        );
        use std::io::Write;
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() || line.trim() != "yes" {
            eprintln!("aborted.");
            process::exit(1);
        }
    }

    let mut command_args = vec!["program".to_string(), "close".to_string()];
    match target {
        CloseTarget::Account(address) => command_args.push(address),
        CloseTarget::Buffers => command_args.push("--buffers".to_string()),
    }
    command_args.extend(cluster.solana_flags());
    command_args.extend(cluster.passthrough.iter().cloned());
    run_external_command("solana", &workspace_root, &command_args);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CloseTarget {
    Account(String),
    Buffers,
}

impl CloseTarget {
    fn label(&self) -> String {
        match self {
            CloseTarget::Account(address) => address.clone(),
            CloseTarget::Buffers => "all dangling buffers".to_string(),
        }
    }
}

fn parse_close_target(args: &mut Vec<String>) -> Result<CloseTarget, String> {
    let buffers = take_bare_flags(args, &["--buffers"]);
    let program_ids = take_flag_values(args, "--program-id")?;
    let buffer_ids = take_flag_values(args, "--buffer")?;

    if buffers > 1 {
        return Err("--buffers may only be passed once".to_string());
    }
    if program_ids.len() > 1 {
        return Err("--program-id may only be passed once".to_string());
    }
    if buffer_ids.len() > 1 {
        return Err("--buffer may only be passed once".to_string());
    }

    let target_count = usize::from(buffers == 1) + program_ids.len() + buffer_ids.len();
    if target_count == 0 {
        return Err("pass --program-id <pubkey>, --buffer <pubkey>, or --buffers".to_string());
    }
    if target_count > 1 {
        return Err("pass exactly one of --program-id, --buffer, or --buffers".to_string());
    }

    if buffers == 1 {
        Ok(CloseTarget::Buffers)
    } else if let Some(address) = program_ids.into_iter().next() {
        Ok(CloseTarget::Account(address))
    } else {
        Ok(CloseTarget::Account(
            buffer_ids
                .into_iter()
                .next()
                .expect("target_count proved one buffer target"),
        ))
    }
}

/// `hopper migrate`, drive a `LayoutMigration` upgrade against a
/// deployed program. In practice this rebuilds the current (v2) program
/// and performs an on-chain upgrade against the existing program id, so
/// the new bytecode (carrying the new layout handlers) replaces the old
/// one in a single upgrade transaction. The layout-level migration plan
/// (which account fields change) is reported via `hopper plan` /
/// `hopper manager plan`; this command performs the bytecode side.
pub fn cmd_migrate(args: &[String]) {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_migrate_usage();
        return;
    }
    // A migrate is an upgrade with a louder banner. Reuse the upgrade
    // path so the cluster/keypair/confirmation handling stays in one
    // place.
    eprintln!("hopper migrate: performing a LayoutMigration bytecode upgrade");
    cmd_upgrade(args);
}

/// Pull the value following any of `flags` out of `args`, removing both
/// the flag and its value. Returns the first match found.
fn take_flag_value(args: &mut Vec<String>, flags: &[&str]) -> Option<String> {
    let mut i = 0;
    while i < args.len() {
        if flags.contains(&args[i].as_str()) {
            if i + 1 < args.len() {
                let value = args.remove(i + 1);
                args.remove(i);
                return Some(value);
            }
            args.remove(i);
            return None;
        }
        i += 1;
    }
    None
}

pub(crate) fn take_bare_flags(args: &mut Vec<String>, flags: &[&str]) -> usize {
    let mut count = 0;
    while let Some(pos) = args.iter().position(|a| flags.contains(&a.as_str())) {
        args.remove(pos);
        count += 1;
    }
    count
}

pub(crate) fn take_flag_values(args: &mut Vec<String>, flag: &str) -> Result<Vec<String>, String> {
    let mut values = Vec::new();
    while let Some(pos) = args.iter().position(|a| a == flag) {
        args.remove(pos);
        if pos >= args.len() {
            return Err(format!("{flag} requires a value"));
        }
        values.push(args.remove(pos));
    }
    Ok(values)
}

fn print_upgrade_usage() {
    eprintln!("Usage: hopper upgrade --program-id <path|pubkey> [--cluster <name>] [--keypair <path>] [--commitment <level>] [--no-build] [-y|--yes]");
    eprintln!();
    eprintln!("Rebuild the current SBF program and upgrade an existing program id");
    eprintln!("via the BPF Loader Upgradeable. Mainnet requires --cluster mainnet-beta");
    eprintln!("and prompts for confirmation unless --yes is passed.");
}

fn print_close_usage() {
    eprintln!("Usage: hopper close (--program-id <pubkey> | --buffer <pubkey> | --buffers) [--cluster <name>] [--keypair <path>] [-y|--yes]");
    eprintln!();
    eprintln!("Close an upgradeable program or buffer and reclaim its rent.");
    eprintln!("Always prompts for confirmation unless --yes is passed.");
}

fn print_migrate_usage() {
    eprintln!("Usage: hopper migrate --program-id <path|pubkey> [--cluster <name>] [--keypair <path>] [--no-build] [-y|--yes]");
    eprintln!();
    eprintln!("Perform a LayoutMigration bytecode upgrade against a deployed program.");
    eprintln!("Equivalent to `hopper upgrade` with a migration banner; use `hopper plan`");
    eprintln!("to inspect the field-level layout migration plan beforehand.");
}

pub fn cmd_dump(args: &[String]) {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print_dump_usage();
        return;
    }

    let cwd = workspace::current_dir().unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let project_root = workspace::find_project_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    let workspace_root = workspace::find_workspace_root(&cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });

    let (common, dump_options) = parse_dump_args(args).unwrap_or_else(|err| {
        eprintln!("hopper dump failed: {err}");
        process::exit(1);
    });

    if !common.no_build {
        build_sbf(&project_root, &workspace_root, common.package.as_deref());
    }

    let artifact = resolve_sbf_artifact(&project_root, &workspace_root, common.package.as_deref())
        .unwrap_or_else(|err| {
            eprintln!("hopper dump failed: {err}");
            process::exit(1);
        });

    let output = run_objdump(
        &workspace_root,
        &artifact,
        dump_options.tool.as_deref(),
        dump_options.source_interleave,
    )
    .unwrap_or_else(|err| {
        eprintln!("hopper dump failed: {err}");
        process::exit(1);
    });

    if let Some(out_path) = dump_options.out {
        workspace::write_text_file(&out_path, &output, true).unwrap_or_else(|err| {
            eprintln!("hopper dump failed: {err}");
            process::exit(1);
        });
        println!("Wrote disassembly to {}", out_path.display());
    } else {
        print!("{output}");
    }
}

fn run_cargo_command(project_root: &Path, args: &[String]) {
    let display = workspace::display_command("cargo", args);
    let sbf_build = args.first().map(|arg| arg == "build-sbf").unwrap_or(false);
    let status = if sbf_build {
        run_sbf_build_watching_frames(project_root, args)
    } else {
        workspace::run_status("cargo", args, project_root)
    }
    .unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    if !status.success() {
        let code = status.code().unwrap_or(1);
        eprintln!("Command failed: {display}");
        process::exit(code);
    }
}

/// The line `cargo-build-sbf` prints when a function's stack frame exceeds
/// the 4,096-byte SBF frame. The builder keeps the artifact and exits 0;
/// the frame is undefined behavior on chain, so `hopper build` fails on it.
const FRAME_OVERFLOW_MARKER: &str = "overflows the maximum allowed frame space";

/// The frame-overflow lines in a builder's stderr, if any.
fn frame_overflow_lines(stderr: &str) -> Vec<&str> {
    stderr
        .lines()
        .filter(|line| line.contains(FRAME_OVERFLOW_MARKER))
        .collect()
}

/// Run `cargo build-sbf` with its stderr streamed through, and refuse the
/// build when the builder reported a stack frame overflow.
fn run_sbf_build_watching_frames(
    project_root: &Path,
    args: &[String],
) -> Result<std::process::ExitStatus, String> {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    let display = workspace::display_command("cargo", args);
    let mut child = Command::new("cargo")
        .args(args)
        .current_dir(project_root)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Failed to run {display}: {err}"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("Failed to capture the builder's stderr for {display}"))?;
    let mut overflow: Vec<String> = Vec::new();
    for line in BufReader::new(stderr).lines() {
        let line = line.map_err(|err| format!("Failed to read the builder's stderr: {err}"))?;
        if !frame_overflow_lines(&line).is_empty() {
            overflow.push(line.clone());
        }
        eprintln!("{line}");
    }
    let status = child
        .wait()
        .map_err(|err| format!("Failed to wait for {display}: {err}"))?;
    if !overflow.is_empty() {
        let mut message = String::from(
            "cargo-build-sbf reported a stack frame overflow and still wrote the artifact. \
             A frame past 4,096 bytes is undefined behavior on chain; split the handler, \
             box the large locals, or lower the inlining before deploying:",
        );
        for line in &overflow {
            message.push_str("\n  ");
            message.push_str(line);
        }
        return Err(message);
    }
    Ok(status)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeployAllocationSizes {
    artifact: usize,
    max_len: usize,
    program: usize,
    programdata: usize,
    buffer: usize,
}

impl DeployAllocationSizes {
    fn new(artifact: usize, max_len: usize) -> Result<Self, String> {
        if max_len < artifact {
            return Err(format!(
                "--max-len {max_len} is smaller than the {artifact}-byte SBF artifact"
            ));
        }
        let programdata = PROGRAMDATA_METADATA_LEN
            .checked_add(max_len)
            .ok_or_else(|| "ProgramData allocation length overflowed usize".to_string())?;
        let buffer = BUFFER_METADATA_LEN
            .checked_add(artifact)
            .ok_or_else(|| "buffer allocation length overflowed usize".to_string())?;
        if programdata > MAX_PERMITTED_ACCOUNT_DATA_LEN {
            return Err(format!(
                "ProgramData would require {programdata} bytes, above Solana's {}-byte account-data limit",
                MAX_PERMITTED_ACCOUNT_DATA_LEN
            ));
        }
        if buffer > MAX_PERMITTED_ACCOUNT_DATA_LEN {
            return Err(format!(
                "deployment buffer would require {buffer} bytes, above Solana's {}-byte account-data limit",
                MAX_PERMITTED_ACCOUNT_DATA_LEN
            ));
        }
        Ok(Self {
            artifact,
            max_len,
            program: UPGRADEABLE_PROGRAM_ACCOUNT_LEN,
            programdata,
            buffer,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DeployCostQuote {
    slot: u64,
    sizes: DeployAllocationSizes,
    program_rent: u64,
    programdata_rent: u64,
    buffer_rent_floor: u64,
}

impl DeployCostQuote {
    fn permanent_rent(self) -> Result<u64, String> {
        self.program_rent
            .checked_add(self.programdata_rent)
            .ok_or_else(|| "permanent deployment rent overflowed u64".to_string())
    }
}

fn parse_deploy_max_len(args: &[String], artifact_len: usize) -> Result<usize, String> {
    let mut found = None;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        let raw = if arg == "--max-len" {
            i += 1;
            args.get(i)
                .ok_or_else(|| "--max-len requires a byte length".to_string())?
                .as_str()
        } else if let Some(raw) = arg.strip_prefix("--max-len=") {
            raw
        } else {
            i += 1;
            continue;
        };
        if found.is_some() {
            return Err("--max-len may only be passed once".to_string());
        }
        found = Some(
            raw.parse::<usize>()
                .map_err(|_| format!("invalid --max-len byte length: {raw}"))?,
        );
        i += 1;
    }
    Ok(found.unwrap_or(artifact_len))
}

fn fetch_deploy_cost_quote(
    rpc_url: &str,
    commitment: Option<&str>,
    sizes: DeployAllocationSizes,
) -> Result<DeployCostQuote, String> {
    let commitment = parse_deploy_quote_commitment(commitment)?;
    let rpc = RpcClient::new_with_commitment(rpc_url.to_string(), commitment);
    let slot = rpc
        .get_slot()
        .map_err(|err| format!("could not read the cluster slot: {err}"))?;
    let rent = |size| {
        rpc.get_minimum_balance_for_rent_exemption(size)
            .map_err(|err| format!("getMinimumBalanceForRentExemption({size}) failed: {err}"))
    };
    Ok(DeployCostQuote {
        slot,
        sizes,
        program_rent: rent(sizes.program)?,
        programdata_rent: rent(sizes.programdata)?,
        buffer_rent_floor: rent(sizes.buffer)?,
    })
}

fn parse_deploy_quote_commitment(value: Option<&str>) -> Result<CommitmentConfig, String> {
    match value.unwrap_or("confirmed") {
        "processed" => Ok(CommitmentConfig::processed()),
        "confirmed" => Ok(CommitmentConfig::confirmed()),
        "finalized" => Ok(CommitmentConfig::finalized()),
        other => Err(format!(
            "unsupported --commitment for a deploy quote: {other} (expected processed, confirmed, or finalized)"
        )),
    }
}

fn format_sol(lamports: u64) -> String {
    format!(
        "{}.{:09} SOL",
        lamports / 1_000_000_000,
        lamports % 1_000_000_000
    )
}

fn print_deploy_cost_quote(
    cluster: &crate::cmd::cluster::ClusterArgs,
    artifact: &Path,
    quote: DeployCostQuote,
) -> Result<(), String> {
    let permanent = quote.permanent_rent()?;
    println!("Hopper loader-v3 deploy cost (read-only; no transaction sent)");
    println!(
        "  cluster:      {} ({}) ({} commitment; RPC reads started at slot {})",
        cluster.label,
        cluster.display_url(),
        cluster.commitment.as_deref().unwrap_or("confirmed"),
        quote.slot
    );
    println!(
        "  artifact:     {} ({} bytes)",
        artifact.display(),
        quote.sizes.artifact
    );
    println!("  max_len:      {} bytes", quote.sizes.max_len);
    println!("  permanent locked rent:");
    println!(
        "    Program     {:>10} bytes  {:>12} lamports  ({})",
        quote.sizes.program,
        quote.program_rent,
        format_sol(quote.program_rent)
    );
    println!(
        "    ProgramData {:>10} bytes  {:>12} lamports  ({})",
        quote.sizes.programdata,
        quote.programdata_rent,
        format_sol(quote.programdata_rent)
    );
    println!(
        "    total                    {:>12} lamports  ({})",
        permanent,
        format_sol(permanent)
    );
    println!("  transient deployment buffer (stock Solana CLI):");
    println!(
        "    Buffer      {:>10} bytes  {:>12} lamports funded  ({})",
        quote.sizes.buffer,
        quote.programdata_rent,
        format_sol(quote.programdata_rent)
    );
    println!(
        "    rent floor for that Buffer account: {} lamports ({})",
        quote.buffer_rent_floor,
        format_sol(quote.buffer_rent_floor)
    );
    println!("    The CLI funds the buffer at the ProgramData requirement. Loader v3 returns");
    println!("    the full balance to the payer before ProgramData allocation, so it is");
    println!("    recycled working capital, not additional permanent rent.");
    println!("  excluded: transaction fees and optional priority fees (cluster/load dependent)");
    println!("  scope: fresh loader-v3 allocation; existing-program upgrades may only fund growth");
    Ok(())
}

pub(crate) fn run_external_command(program: &str, cwd: &Path, args: &[String]) {
    let display = workspace::display_command(program, args);
    let status = workspace::run_status(program, args, cwd).unwrap_or_else(|err| {
        eprintln!("{err}");
        process::exit(1);
    });
    if !status.success() {
        let code = status.code().unwrap_or(1);
        eprintln!("Command failed: {display}");
        process::exit(code);
    }
}

#[derive(Default)]
struct CommonLifecycleOptions {
    no_build: bool,
    package: Option<String>,
}

#[derive(Default)]
struct DumpOptions {
    out: Option<PathBuf>,
    tool: Option<String>,
    /// Pass `-S` to llvm-objdump so DWARF source lines are interleaved
    /// with disassembly. Requires the `.so` to have been built with
    /// debug info (`cargo build-sbf` keeps it; `--release --strip` does
    /// not).
    source_interleave: bool,
}

fn parse_lifecycle_args(args: &[String]) -> Result<(CommonLifecycleOptions, Vec<String>), String> {
    let mut common = CommonLifecycleOptions::default();
    let mut passthrough = Vec::new();
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--no-build" => {
                common.no_build = true;
                i += 1;
            }
            "-p" | "--package" => {
                if i + 1 >= args.len() {
                    return Err(format!("{} requires a package name", args[i]));
                }
                common.package = Some(args[i + 1].clone());
                i += 2;
            }
            other => {
                passthrough.push(other.to_string());
                i += 1;
            }
        }
    }

    Ok((common, passthrough))
}

fn parse_dump_args(args: &[String]) -> Result<(CommonLifecycleOptions, DumpOptions), String> {
    let mut common = CommonLifecycleOptions::default();
    let mut dump = DumpOptions::default();
    let mut i = 0;

    while i < args.len() {
        match args[i].as_str() {
            "--no-build" => {
                common.no_build = true;
                i += 1;
            }
            "-p" | "--package" => {
                if i + 1 >= args.len() {
                    return Err(format!("{} requires a package name", args[i]));
                }
                common.package = Some(args[i + 1].clone());
                i += 2;
            }
            "--out" => {
                if i + 1 >= args.len() {
                    return Err("--out requires a path".to_string());
                }
                dump.out = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--tool" => {
                if i + 1 >= args.len() {
                    return Err("--tool requires an executable name".to_string());
                }
                dump.tool = Some(args[i + 1].clone());
                i += 2;
            }
            "-S" | "--source" => {
                dump.source_interleave = true;
                i += 1;
            }
            other => return Err(format!("Unknown dump argument: {other}")),
        }
    }

    Ok((common, dump))
}

fn build_sbf(project_root: &Path, workspace_root: &Path, package: Option<&str>) {
    let command_args =
        locked_sbf_build_args(project_root, workspace_root, package).unwrap_or_else(|err| {
            eprintln!("hopper build failed: {err}");
            process::exit(1);
        });
    run_cargo_command(workspace_root, &command_args);
}

fn locked_sbf_build_args(
    project_root: &Path,
    workspace_root: &Path,
    package: Option<&str>,
) -> Result<Vec<String>, String> {
    let package_args: Vec<String> = package
        .map(|package| vec!["--package".to_string(), package.to_string()])
        .unwrap_or_default();
    let mut command_args = normalize_sbf_build_args(project_root, workspace_root, &package_args)?;
    command_args.push("--".to_string());
    command_args.push("--locked".to_string());
    Ok(command_args)
}

fn normalize_sbf_build_args(
    project_root: &Path,
    workspace_root: &Path,
    cargo_args: &[String],
) -> Result<Vec<String>, String> {
    let mut command_args = vec!["build-sbf".to_string()];
    let mut passthrough = Vec::new();
    let mut manifest_path: Option<PathBuf> = None;
    let mut i = 0;

    while i < cargo_args.len() {
        match cargo_args[i].as_str() {
            "-p" | "--package" => {
                if i + 1 >= cargo_args.len() {
                    return Err(format!("{} requires a package name", cargo_args[i]));
                }
                manifest_path = Some(workspace::resolve_workspace_member_manifest(
                    workspace_root,
                    &cargo_args[i + 1],
                )?);
                i += 2;
            }
            "--manifest-path" => {
                if i + 1 >= cargo_args.len() {
                    return Err("--manifest-path requires a path".to_string());
                }
                manifest_path = Some(PathBuf::from(&cargo_args[i + 1]));
                passthrough.push(cargo_args[i].clone());
                passthrough.push(cargo_args[i + 1].clone());
                i += 2;
            }
            other if other.starts_with("--manifest-path=") => {
                let value = other
                    .split_once('=')
                    .map(|(_, value)| value)
                    .unwrap_or_default();
                manifest_path = Some(PathBuf::from(value));
                passthrough.push(other.to_string());
                i += 1;
            }
            other => {
                passthrough.push(other.to_string());
                i += 1;
            }
        }
    }

    if manifest_path.is_none() {
        manifest_path = Some(project_root.join("Cargo.toml"));
    }

    if !passthrough
        .iter()
        .any(|arg| arg == "--manifest-path" || arg.starts_with("--manifest-path="))
    {
        command_args.push("--manifest-path".to_string());
        command_args.push(
            manifest_path
                .as_ref()
                .expect("manifest path was populated above")
                .display()
                .to_string(),
        );
    }

    command_args.extend(passthrough);
    Ok(command_args)
}

fn resolve_sbf_artifact(
    project_root: &Path,
    workspace_root: &Path,
    package_hint: Option<&str>,
) -> Result<PathBuf, String> {
    let crate_name = resolve_package_name(project_root, package_hint)?;
    let artifact_name = crate_name.replace('-', "_") + ".so";
    let candidates = [
        workspace_root
            .join("target")
            .join("deploy")
            .join(&artifact_name),
        project_root
            .join("target")
            .join("deploy")
            .join(&artifact_name),
    ];

    for candidate in candidates {
        if candidate.exists() {
            return Ok(candidate);
        }
    }

    Err(format!(
        "Could not find {} under target/deploy. Run `hopper build` first or pass -p/--package when running from a workspace root.",
        artifact_name
    ))
}

fn resolve_package_name(project_root: &Path, package_hint: Option<&str>) -> Result<String, String> {
    if let Some(package) = package_hint {
        return Ok(package.to_string());
    }

    let cargo_toml_path = project_root.join("Cargo.toml");
    let cargo_toml = fs::read_to_string(&cargo_toml_path)
        .map_err(|err| format!("Failed to read {}: {err}", cargo_toml_path.display()))?;
    let value: Value = cargo_toml
        .parse()
        .map_err(|err| format!("Failed to parse {}: {err}", cargo_toml_path.display()))?;
    value
        .get("package")
        .and_then(|pkg| pkg.get("name"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "{} does not declare [package].name; rerun with -p/--package <crate>",
                cargo_toml_path.display()
            )
        })
}

fn run_objdump(
    workspace_root: &Path,
    artifact: &Path,
    explicit_tool: Option<&str>,
    source_interleave: bool,
) -> Result<String, String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(tool) = explicit_tool {
        candidates.push(tool.to_string());
    } else if let Ok(tool) = std::env::var("HOPPER_OBJDUMP") {
        if !tool.trim().is_empty() {
            candidates.push(tool);
        }
    }
    candidates.extend([
        "llvm-objdump".to_string(),
        "solana-llvm-objdump".to_string(),
        "rust-objdump".to_string(),
    ]);

    // `-d` disassembles, `-S` interleaves source lines from the
    // embedded DWARF info (matches `objdump -S` / Quasar `dump -S`).
    // `-l` adds line-number prefixes per instruction; we leave that
    // off because it doubles the noise without adding info that
    // `-S` doesn't already give.
    let mut args = vec!["-d".to_string()];
    if source_interleave {
        args.push("-S".to_string());
    }
    args.push(artifact.display().to_string());
    let mut last_error = None;

    for tool in candidates {
        match workspace::run_output(&tool, &args, workspace_root) {
            Ok(output) if output.status.success() => {
                return String::from_utf8(output.stdout)
                    .map_err(|err| format!("objdump output was not valid UTF-8: {err}"));
            }
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                last_error = Some(format!("{} failed: {}", tool, stderr));
            }
            Err(err) => {
                last_error = Some(err);
            }
        }
    }

    Err(last_error.unwrap_or_else(|| {
        "No usable objdump tool found. Set HOPPER_OBJDUMP or pass --tool <executable>.".to_string()
    }))
}

fn scaffold_project(plan: &ScaffoldPlan) -> Result<(), String> {
    let dependency = render_hopper_dependency(plan.local_path.as_deref(), plan.template);
    let cargo_toml = render_cargo_toml(&plan.crate_name, &dependency);
    let source = render_template_lib_rs(plan.template);
    let readme = render_readme(&plan.crate_name, plan.template);
    let bench_readme = render_bench_readme();
    let gitignore = "/target\n";

    workspace::write_text_file(
        &plan.destination.join("Cargo.toml"),
        &cargo_toml,
        plan.force,
    )?;
    workspace::write_text_file(
        &plan.destination.join("src").join("lib.rs"),
        &source,
        plan.force,
    )?;
    workspace::write_text_file(&plan.destination.join("README.md"), &readme, plan.force)?;
    workspace::write_text_file(
        &plan.destination.join("bench").join("README.md"),
        &bench_readme,
        plan.force,
    )?;
    workspace::write_text_file(&plan.destination.join(".gitignore"), gitignore, plan.force)?;

    // Hopper.toml - declarative project config the rest of the CLI
    // (build, test, deploy, doctor) reads to know toolchain choice,
    // testing framework, and backend.
    let project_config = HopperToml::new(plan.crate_name.clone(), plan.template.name().to_string());
    let project_config = HopperToml {
        toolchain: crate::config::ToolchainSection {
            kind: plan.toolchain.clone(),
        },
        testing: crate::config::TestingSection {
            framework: plan.testing.clone(),
        },
        backend: crate::config::BackendSection {
            default: plan.backend.clone(),
        },
        ..project_config
    };
    project_config.save(&plan.destination)?;
    keep_scaffold_buildable(&plan.destination, &cargo_toml)
}

// Let Cargo resolve explicit members, globs and excludes before deciding
// whether this scaffold needs a workspace of its own.
fn keep_scaffold_buildable(project: &Path, manifest: &str) -> Result<(), String> {
    let project = std::path::absolute(project).map_err(|e| e.to_string())?;
    if !project
        .ancestors()
        .skip(1)
        .any(|p| p.join("Cargo.toml").is_file())
    {
        return Ok(());
    }
    let path = project.join("Cargo.toml");
    let result = Command::new("cargo")
        .args(["locate-project", "--workspace", "--manifest-path"])
        .arg(&path)
        .output()
        .map_err(|e| {
            format!(
                "Cannot determine workspace membership for {}. {e}",
                path.display()
            )
        })?;
    if !result.status.success() {
        let message = String::from_utf8_lossy(&result.stderr);
        if !message.contains("current package believes it's in a workspace when it's not") {
            return Err(message.trim().to_owned());
        }
        workspace::write_text_file(&path, &format!("{manifest}\n[workspace]\n"), true)?;
    }
    Ok(())
}

fn infer_crate_name(destination: &Path) -> String {
    destination
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or_default()
        .to_string()
}

fn normalize_crate_name(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    let mut last_was_separator = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            output.push(ch.to_ascii_lowercase());
            last_was_separator = false;
        } else if !last_was_separator {
            output.push('_');
            last_was_separator = true;
        }
    }
    output.trim_matches('_').to_string()
}

/// The `hopper` dependency line of a new or ported crate.
///
/// It keeps `hopper-lang`'s default features. They hold `simd-0449`, the entry
/// path that takes the accounts from the table the loader writes, which is
/// the build Hopper's compute and size figures are measured on. Turning the
/// defaults off would quietly put every new program back on the account walk.
pub(super) fn render_hopper_dependency(local_path: Option<&str>, template: Template) -> String {
    let features = template.cargo_features();
    match local_path {
        Some(path) => format!(
            "hopper = {{ path = \"{}\", package = \"hopper-lang\", features = [{features}] }}",
            path.replace('\\', "/")
        ),
        None => format!(
            "hopper = {{ package = \"hopper-lang\", version = \"{}\", features = [{features}] }}",
            env!("CARGO_PKG_VERSION")
        ),
    }
}

fn render_template_lib_rs(template: Template) -> String {
    match template {
        Template::Minimal => render_lib_rs(),
        Template::NftMint => render_lib_rs_nft_mint(),
        Template::Token2022Vault => render_lib_rs_token_2022_vault(),
        Template::DefiVault => render_lib_rs_defi_vault(),
        Template::QuasarPort => render_lib_rs_quasar_port(),
    }
}

pub(super) fn render_cargo_toml(crate_name: &str, dependency: &str) -> String {
    format!(
        "[package]\nname = \"{crate_name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\nlicense = \"Apache-2.0\"\npublish = false\ndescription = \"Hopper program scaffold\"\n\n# `cdylib` alone: with an rlib in the list cargo drops `-C lto` for the\n# on-chain artifact and the release profile below loses its size win. Unit\n# tests live in src/lib.rs under #[cfg(test)], which needs no rlib.\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\n{dependency}\n\n[lints.rust]\nunexpected_cfgs = {{ level = \"allow\", check-cfg = ['cfg(target_os, values(\"solana\"))'] }}\n\n# On-chain release profile: a single code-generation unit and full LTO.\n# Application arithmetic keeps overflow checks enabled.\n[profile.release]\noverflow-checks = true\nlto = \"fat\"\ncodegen-units = 1\n\n[profile.release.build-override]\nopt-level = 3\nincremental = false\ncodegen-units = 1\n\n# The reviewed Hopper substrate opts back out of overflow checks: its\n# arithmetic is explicitly checked/widened where it matters and its parsing\n# loops are bounds-guarded by construction, so the flag only adds flat CU\n# there. YOUR program crate keeps full checking. This mirrors the Hopper\n# workspace's own release profile, which is the configuration used for its\n# published CU figures.\n[profile.release.package.hopper-native]\noverflow-checks = false\n[profile.release.package.hopper-runtime]\noverflow-checks = false\n[profile.release.package.hopper-lang]\noverflow-checks = false\n"
    )
}

fn render_lib_rs() -> String {
    r##"#![cfg_attr(target_os = "solana", no_std)]

use hopper::prelude::*;

hopper::nostd_runtime!();

#[account(discriminator = 1)]
pub struct Config {
    pub authority: Address,
    pub bump: u8,
}

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(mut)]
    pub authority: Signer<'info>,

    // Created when the context binds, before the handler runs.
    #[account(init, payer = authority)]
    pub config: InitAccount<'info, Config>,

    pub system_program: Program<'info, System>,
}

#[program]
mod app {
    use super::*;

    #[instruction(0)]
    pub fn initialize(ctx: Ctx<Initialize>) -> ProgramResult {
        ctx.accounts.initialize()
    }
}

impl<'info> Initialize<'info> {
    pub fn initialize(&self) -> ProgramResult {
        let mut config = self.config.get_mut_after_init()?;
        config.set_inner(*self.authority.key(), 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_constants_are_stable() {
        assert_eq!(Config::DISC, 1);
        assert_eq!(Config::VERSION, 1);
        assert!(Config::INIT_SPACE >= 33);
    }
}
"##
    .to_string()
}

fn render_lib_rs_quasar_port() -> String {
    include_str!("../../templates/quasar-port.rs").to_owned()
}

fn render_readme(crate_name: &str, template: Template) -> String {
    let mut readme = format!(
        "# {crate_name}\n\nGenerated with `hopper init` (template: `{}`). Hopper-native by default, proc-macro authoring path enabled.\n\nDocs: <https://hopperzero.dev>\n\n## Verify\n\n```bash\nhopper build --host    # host typecheck\nhopper test\nhopper build           # SBF build\n```\n\n## Project config\n\nSee `Hopper.toml` for the declarative project configuration\n(toolchain, testing framework, default backend).\n\n## Benchmarks\n\n`hopper profile bench` runs the framework primitive lab. Add scenario-specific benchmarks under `bench/`.\n",
        template.name()
    );
    if template == Template::QuasarPort {
        readme.push_str("\n## Approve multisig changes\n\nFor `rename` and `add_signer`, pass the writable multisig, a signing authority, and up to nine additional signers. The signatures must cover the stored threshold of distinct members. A 2-of-3 account needs signatures from two different members in the same instruction.\n");
    }
    readme
}

fn render_bench_readme() -> String {
    "# Benchmarks\n\nThis directory is reserved for scenario-specific benchmarks once the program has real instruction flows worth profiling. Hopper's framework-wide primitive lab is available through `hopper profile bench`.\n".to_string()
}

fn render_lib_rs_nft_mint() -> String {
    r##"//! Hopper NFT mint scaffold. Uses the `hopper-metaplex` crate to
//! create an NFT metadata + master-edition pair (1-of-1) on top of an
//! existing SPL mint that the caller has already initialised and minted
//! one token to. Two instructions: `create_metadata` and
//! `create_master_edition`.

#![cfg_attr(target_os = "solana", no_std)]
#![allow(dead_code)]

use hopper::prelude::*;
use hopper::hopper_load;

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[cfg(target_os = "solana")]
hopper::fast_entrypoint!(process_instruction, 8);

fn process_instruction(
    _program_id: &Address,
    accounts: &[AccountView],
    data: &[u8],
) -> ProgramResult {
    let (disc, rest) = data.split_first().ok_or(ProgramError::InvalidInstructionData)?;
    match *disc {
        0 => create_metadata(accounts, rest),
        1 => create_master_edition(accounts, rest),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn create_metadata(accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    hopper_load!(accounts => [authority, mint, metadata, system_program, mpl]);
    authority.require_signer()?;
    metadata.require_writable()?;
    if mpl.address().as_array() != MPL_TOKEN_METADATA_PROGRAM_ID.as_array() {
        return Err(ProgramError::IncorrectProgramId);
    }
    // Wire format: [name_len:u8][name][sym_len:u8][sym][uri_len:u8][uri][sfbp:u16][is_mutable:u8]
    let (name, rest) = read_short_string(data)?;
    let (symbol, rest) = read_short_string(rest)?;
    let (uri, rest) = read_short_string(rest)?;
    if rest.len() < 3 { return Err(ProgramError::InvalidInstructionData); }
    let sfbp = u16::from_le_bytes([rest[0], rest[1]]);
    let is_mutable = rest[2] != 0;
    CreateMetadataAccountV3 {
        metadata, mint,
        mint_authority: authority, payer: authority, update_authority: authority,
        system_program, rent: None,
        data: DataV2::simple(name, symbol, uri, sfbp),
        is_mutable,
    }.invoke()
}

fn create_master_edition(accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    hopper_load!(accounts => [authority, mint, metadata, master_edition, token_program, system_program, mpl]);
    authority.require_signer()?;
    if mpl.address().as_array() != MPL_TOKEN_METADATA_PROGRAM_ID.as_array() {
        return Err(ProgramError::IncorrectProgramId);
    }
    if data.len() < 8 { return Err(ProgramError::InvalidInstructionData); }
    let max_supply = u64::from_le_bytes([data[0],data[1],data[2],data[3],data[4],data[5],data[6],data[7]]);
    CreateMasterEditionV3 {
        edition: master_edition, mint, update_authority: authority, mint_authority: authority,
        payer: authority, metadata, token_program, system_program, rent: None,
        max_supply: Some(max_supply),
    }.invoke()
}

fn read_short_string(data: &[u8]) -> Result<(&str, &[u8]), ProgramError> {
    let (&n, rest) = data.split_first().ok_or(ProgramError::InvalidInstructionData)?;
    if rest.len() < n as usize { return Err(ProgramError::InvalidInstructionData); }
    let (s, tail) = rest.split_at(n as usize);
    let s = core::str::from_utf8(s).map_err(|_| ProgramError::InvalidInstructionData)?;
    Ok((s, tail))
}
"##
        .to_string()
}

fn render_lib_rs_token_2022_vault() -> String {
    r##"//! Hopper Token-2022 vault scaffold. Validates that an incoming
//! Token-2022 mint has none of the unsafe extensions (transfer fee,
//! permanent delegate, confidential transfer, non-transferable,
//! transfer hook) before accepting deposits. Pattern: extension
//! screening as a first-class gate.

#![cfg_attr(target_os = "solana", no_std)]
#![allow(dead_code)]

use hopper::prelude::*;
use hopper::account::TypedAddress;
use hopper::hopper_load;
use hopper::hopper_token_2022::check_safe_token_2022_mint;

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Clone, Copy)]
pub struct Authority;
#[derive(Clone, Copy)]
pub struct Mint;

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 1, version = 1)]
pub struct Vault {
    pub authority: TypedAddress<Authority>,
    pub mint: TypedAddress<Mint>,
    pub bump: u8,
}

#[cfg(target_os = "solana")]
hopper::fast_entrypoint!(process_instruction, 4);

fn process_instruction(
    _program_id: &Address,
    accounts: &[AccountView],
    data: &[u8],
) -> ProgramResult {
    let (disc, _) = data.split_first().ok_or(ProgramError::InvalidInstructionData)?;
    match *disc {
        0 => screen_mint(accounts),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn screen_mint(accounts: &[AccountView]) -> ProgramResult {
    hopper_load!(accounts => [mint]);
    let mint_data = mint.try_borrow()?;
    check_safe_token_2022_mint(&mint_data)?;
    Ok(())
}
"##
    .to_string()
}

// ---------------------------------------------------------------------------
// Build-time helpers
// ---------------------------------------------------------------------------

/// Snapshot the size in bytes of every `.so` file inside a `target/deploy/`
/// directory. Returns an empty map if the directory does not exist
/// (first build of a fresh project).
fn snapshot_so_sizes(deploy_dir: &Path) -> std::collections::HashMap<PathBuf, u64> {
    let mut map = std::collections::HashMap::new();
    let entries = match fs::read_dir(deploy_dir) {
        Ok(it) => it,
        Err(_) => return map,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(OsStr::to_str) != Some("so") {
            continue;
        }
        if let Ok(meta) = fs::metadata(&path) {
            map.insert(path, meta.len());
        }
    }
    map
}

/// Compare a before/after snapshot of deploy artefact sizes and print
/// a human-readable line per binary that changed. Format:
///
/// ```text
///   ✔ my_program.so   56.6 KiB (-1.2 KiB)
/// ```
///
/// New binaries (present in `after` but not `before`) print with `(new)`.
/// Removed binaries are silent - `cargo build-sbf` doesn't usually
/// remove artefacts and we'd rather not draw attention if it does.
fn report_size_delta(
    before: &std::collections::HashMap<PathBuf, u64>,
    after: &std::collections::HashMap<PathBuf, u64>,
) {
    let mut printed_any = false;
    let mut paths: Vec<&PathBuf> = after.keys().collect();
    paths.sort();
    for path in paths {
        let new = after[path];
        let prev = before.get(path).copied();
        let name = path
            .file_name()
            .and_then(OsStr::to_str)
            .unwrap_or("<unknown>");
        let new_size = crate::style::human_size(new);
        let line = match prev {
            None => format!(
                "  {} {}  {}  {}",
                crate::style::success(""),
                crate::style::bold(name),
                crate::style::dim(&new_size),
                crate::style::dim("(new)")
            ),
            Some(p) if p == new => continue,
            Some(p) => {
                let delta = new as i64 - p as i64;
                let sign = if delta >= 0 { "+" } else { "" };
                let delta_kib = delta as f64 / 1024.0;
                let delta_str = format!("({sign}{delta_kib:.2} KiB)");
                // Colour-cue: green when shrinking, yellow when
                // growing, dim for an unchanged-size rebuild (which
                // we already filter out above).
                let coloured_delta = if delta < 0 {
                    crate::style::color(83, &delta_str)
                } else if delta > 0 {
                    crate::style::color(208, &delta_str)
                } else {
                    crate::style::dim(&delta_str)
                };
                format!(
                    "  {} {}  {}  {}",
                    crate::style::success(""),
                    crate::style::bold(name),
                    crate::style::dim(&new_size),
                    coloured_delta
                )
            }
        };
        if !printed_any {
            println!();
        }
        println!("{line}");
        printed_any = true;
    }
}

fn render_lib_rs_defi_vault() -> String {
    r##"//! Hopper DeFi vault scaffold. Authority + balance state with
//! segment-level borrow tracking, PDA-bound vault, and the canonical
//! verify-only PDA path that saves ~350 CU per instruction over
//! `find_program_address`.

#![cfg_attr(target_os = "solana", no_std)]
#![allow(dead_code)]

use hopper::prelude::*;
use hopper::account::TypedAddress;
use hopper::hopper_load;
use hopper::systems::{find_and_verify_pda, SegmentBorrowRegistry};

#[cfg(target_os = "solana")]
mod __hopper_sbf {
    hopper::no_allocator!();
    hopper::nostd_panic_handler!();
}

#[derive(Clone, Copy)]
pub struct Authority;

#[derive(Clone, Copy)]
#[repr(C)]
#[hopper::state(disc = 1, version = 1)]
pub struct Vault {
    pub authority: TypedAddress<Authority>,
    pub balance: WireU64,
    pub bump: u8,
}

#[cfg(target_os = "solana")]
hopper::fast_entrypoint!(process_instruction, 3);

fn process_instruction(
    program_id: &Address,
    accounts: &[AccountView],
    data: &[u8],
) -> ProgramResult {
    let (disc, rest) = data.split_first().ok_or(ProgramError::InvalidInstructionData)?;
    match *disc {
        0 => deposit(program_id, accounts, rest),
        1 => withdraw(program_id, accounts, rest),
        _ => Err(ProgramError::InvalidInstructionData),
    }
}

fn deposit(program_id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    hopper_load!(accounts => [user, vault]);
    user.require_signer()?;
    vault.require_writable()?;
    find_and_verify_pda(vault, &[b"vault", user.address().as_ref()], program_id)?;

    if data.len() < 8 { return Err(ProgramError::InvalidInstructionData); }
    let amount = u64::from_le_bytes([data[0],data[1],data[2],data[3],data[4],data[5],data[6],data[7]]);

    // Segment-safe balance bump: locks just the 8 bytes of `balance`.
    let mut borrows = SegmentBorrowRegistry::new();
    let mut balance = vault.segment_mut::<WireU64>(&mut borrows, Vault::BALANCE_ABS_OFFSET, 8)?;
    let next = balance.get().checked_add(amount).ok_or(ProgramError::ArithmeticOverflow)?;
    *balance = WireU64::new(next);
    Ok(())
}

fn withdraw(program_id: &Address, accounts: &[AccountView], data: &[u8]) -> ProgramResult {
    hopper_load!(accounts => [user, vault]);
    user.require_signer()?;
    vault.require_writable()?;
    find_and_verify_pda(vault, &[b"vault", user.address().as_ref()], program_id)?;

    if data.len() < 8 { return Err(ProgramError::InvalidInstructionData); }
    let amount = u64::from_le_bytes([data[0],data[1],data[2],data[3],data[4],data[5],data[6],data[7]]);

    let mut borrows = SegmentBorrowRegistry::new();
    let mut balance = vault.segment_mut::<WireU64>(&mut borrows, Vault::BALANCE_ABS_OFFSET, 8)?;
    let current = balance.get();
    if amount > current { return Err(ProgramError::InsufficientFunds); }
    *balance = WireU64::new(current - amount);
    Ok(())
}
"##
        .to_string()
}

fn print_init_usage() {
    eprintln!("Usage:");
    eprintln!("  hopper init                                  Interactive wizard");
    eprintln!("  hopper init <path> [flags]                   Use saved defaults");
    eprintln!();
    eprintln!("Flags:");
    eprintln!("  --template, -t <name>     {TEMPLATE_CHOICES}");
    eprintln!("  --name <crate-name>       Override the inferred crate name");
    eprintln!("  --local-path <path>       Path-dep on a local Hopper checkout (development)");
    eprintln!(
        "  --yes, -y                 Skip prompts (use saved defaults from ~/.hopper/wizard.toml)"
    );
    eprintln!("  --interactive             Force the wizard even when <path> is supplied");
    eprintln!("  --no-git                  Skip git init / initial commit");
    eprintln!("  --force                   Overwrite existing files at <path>");
}

fn print_build_usage() {
    eprintln!("Usage: hopper build [--host|--sbf] [--no-lint] [-w|--watch] [cargo args...]");
    eprintln!();
    eprintln!("Build the current Hopper project. Default mode is SBF (`cargo build-sbf`).");
    eprintln!("An SBF build ends with the warnings of `hopper lint`; `--no-lint` skips them.");
    eprintln!();
    eprintln!("Common cargo args that pass through:");
    eprintln!("  --features <NAME[,NAME]>   enable cargo features");
    eprintln!("  --no-default-features      disable the package's default features");
    eprintln!("  --arch v3                  target sBPF v3 (SBF mode)");
    eprintln!("  --release                  build with optimisations (host mode only)");
    eprintln!("  -p, --package <NAME>       build a specific workspace member");
    eprintln!();
    eprintln!("Examples:");
    eprintln!("  hopper build                              # SBF build of the current package");
    eprintln!("  hopper build --features cu-trace          # SBF build with cu-trace on");
    eprintln!("  hopper build --host --features metaplex   # host build for unit tests");
    eprintln!("  hopper build -w                           # watch + rebuild on file change");
}

fn print_test_usage() {
    eprintln!("Usage: hopper test [-w|--watch] [cargo test args...]");
    eprintln!();
    eprintln!("Run the current Hopper project's host-side test suite (`cargo test`).");
    eprintln!();
    eprintln!("Common cargo args that pass through:");
    eprintln!("  --features <NAME[,NAME]>   enable cargo features");
    eprintln!("  --no-default-features      disable the package's default features");
    eprintln!("  --no-fail-fast             keep running after a test failure");
    eprintln!("  --test <NAME>              run a single integration test target");
    eprintln!("  -- --nocapture             show stdout from passing tests");
    eprintln!();
    eprintln!("Examples:");
    eprintln!("  hopper test                                       # default suite");
    eprintln!("  hopper test --features agave-runtime              # incl. Agave-runtime tests");
    eprintln!(
        "  hopper test --test agave_spl_token_cpi -- --ignored   # run a gated integration test"
    );
}

fn print_deploy_usage() {
    eprintln!(
        "Usage: hopper deploy [--dry-run] [--no-build] [-p|--package <crate>] [solana program deploy args]"
    );
    eprintln!();
    eprintln!("Build the current Hopper SBF program if needed, then run `solana program deploy`.");
    eprintln!();
    eprintln!("Options:");
    eprintln!(
        "  --dry-run           Query live rent for the exact artifact and send no transaction."
    );
    eprintln!("  --no-build          Reuse the existing target/deploy artifact.");
    eprintln!("  -p, --package       Select a workspace package.");
    eprintln!("  --max-len <bytes>   Reserve ProgramData headroom (forwarded to Solana CLI).");
}

fn print_dump_usage() {
    eprintln!("Usage: hopper dump [--no-build] [-p|--package <crate>] [--tool <objdump>] [--out <path>] [-S|--source]");
    eprintln!();
    eprintln!(
        "Disassemble the built SBF `.so` using llvm-objdump, solana-llvm-objdump, or rust-objdump."
    );
    eprintln!();
    eprintln!("Options:");
    eprintln!("  --no-build         Skip the rebuild and dump the existing .so.");
    eprintln!("  -p, --package      Workspace member to build/dump (default: current crate).");
    eprintln!("  --tool <name>      Override the objdump executable.");
    eprintln!("  --out <path>       Write the disassembly to a file instead of stdout.");
    eprintln!(
        "  -S, --source       Interleave source lines from DWARF (passes `-S` to llvm-objdump)."
    );
    eprintln!("                     Requires the .so to retain debug info.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_starters_keep_workspace_membership_only_when_requested() {
        let dir = crate::sdk_dir::Staging::new(&std::env::temp_dir(), Path::new("")).unwrap();
        let parent = dir.path().join("Cargo.toml");
        let workspace = "[workspace]\nmembers = [\"programs/*\"]\n";
        fs::write(&parent, workspace).unwrap();
        let manifest = "[package]\nname = \"starter\"\nversion = \"0.1.0\"\n";
        for (name, independent) in [("programs/starter", false), ("scratch/starter", true)] {
            let dest = dir.path().join(name);
            fs::create_dir_all(dest.join("src")).unwrap();
            fs::write(dest.join("src/lib.rs"), "").unwrap();
            fs::write(dest.join("Cargo.toml"), manifest).unwrap();
            keep_scaffold_buildable(&dest, manifest).unwrap();
            let actual = fs::read_to_string(dest.join("Cargo.toml")).unwrap();
            assert_eq!(actual.contains("[workspace]"), independent);
        }
        assert_eq!(fs::read_to_string(parent).unwrap(), workspace);
    }

    #[test]
    fn crate_name_normalization_is_stable() {
        assert_eq!(
            normalize_crate_name("My Hopper Program"),
            "my_hopper_program"
        );
        assert_eq!(normalize_crate_name("hopper-vault"), "hopper_vault");
    }

    #[test]
    fn lifecycle_sbf_builds_are_lockfile_pinned() {
        let root = Path::new("workspace");
        let args = locked_sbf_build_args(root, root, None).unwrap();
        assert_eq!(
            args,
            vec![
                "build-sbf".to_string(),
                "--manifest-path".to_string(),
                root.join("Cargo.toml").display().to_string(),
                "--".to_string(),
                "--locked".to_string(),
            ]
        );
    }

    #[test]
    fn local_path_dependency_is_rendered() {
        // Function signature is `(local_path, template)` now -
        // template determines which feature flags get stamped onto
        // the dependency line.
        let dep = render_hopper_dependency(Some("../hopper"), Template::Minimal);
        assert!(dep.contains("path"));
        // The defaults stay on: they carry the account-table entry path.
        assert!(!dep.contains("default-features"), "{dep}");
        assert!(!dep.contains("hopper-native-backend"));

        // The NFT template adds the `metaplex` feature.
        let dep_nft = render_hopper_dependency(Some("../hopper"), Template::NftMint);
        assert!(dep_nft.contains("metaplex"));
    }

    #[test]
    fn crates_io_dependency_tracks_cli_release_version() {
        let dep = render_hopper_dependency(None, Template::Minimal);
        assert!(dep.contains("package = \"hopper-lang\""));
        assert!(dep.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))));
        assert!(!dep.contains("default-features"), "{dep}");
        assert!(!dep.contains("hopper-native-backend"));
    }

    fn forbidden_first_touch_terms() -> Vec<String> {
        vec![
            ["#", "[hopper", "::context]"].concat(),
            ["#", "[signer]"].concat(),
            ["ctx: ", "Context<"].concat(),
            ["Account", "View"].concat(),
            "program_entrypoint!".to_string(),
            "program_dispatch!".to_string(),
        ]
    }

    #[test]
    fn minimal_template_uses_framework_first_surface() {
        let source = render_lib_rs();

        for forbidden in forbidden_first_touch_terms() {
            assert!(
                !source.contains(&forbidden),
                "minimal template leaked old surface: {forbidden}"
            );
        }

        for required in [
            "#[derive(Accounts)]",
            "pub struct Initialize<'info>",
            "InitAccount<'info, Config>",
            "Signer<'info>",
            "Program<'info, System>",
            "pub fn initialize(ctx: Ctx<Initialize>) -> ProgramResult",
            "ctx.accounts.initialize()",
            "config.set_inner(*self.authority.key(), 0)",
        ] {
            assert!(
                source.contains(required),
                "minimal template missing first-touch surface: {required}"
            );
        }
    }

    #[test]
    fn quasar_port_template_uses_pretty_dynamic_account_surface() {
        let source = render_lib_rs_quasar_port();

        for forbidden in forbidden_first_touch_terms() {
            assert!(
                !source.contains(&forbidden),
                "quasar-port template leaked old surface: {forbidden}"
            );
        }
        for forbidden in [
            "hopper_dynamic_fields!",
            "#[tail(string<32>)]",
            "#[tail(vec<Address, 10>)]",
            "pub fn rename_multisig(multisig",
            "pub fn add_signer(multisig",
        ] {
            assert!(
                !source.contains(forbidden),
                "quasar-port template leaked raw helper path: {forbidden}"
            );
        }

        for required in [
            "#[hopper::account(discriminator = 7, version = 1)]",
            "pub struct Multisig<'a>",
            "pub label: String<'a, 32>",
            "pub signers: Vec<'a, Address, 10>",
            "pub struct RenameMultisig<'info>",
            "pub multisig: Account<'info, Multisig>",
            "pub authority: Signer<'info>",
            "pub fn rename(ctx: Ctx<RenameMultisig>, label: HopperString<32>)",
            "ctx.accounts.rename(label.as_str()?, others)",
        ] {
            assert!(
                source.contains(required),
                "quasar-port template missing first-touch surface: {required}"
            );
        }
    }

    #[test]
    fn package_name_normalization_prefers_cli_hint() {
        let parsed = parse_lifecycle_args(&[
            "--no-build".to_string(),
            "-p".to_string(),
            "hopper-vault".to_string(),
            "--url".to_string(),
            "http://localhost:8899".to_string(),
        ])
        .unwrap();
        assert!(parsed.0.no_build);
        assert_eq!(parsed.0.package.as_deref(), Some("hopper-vault"));
        assert_eq!(parsed.1, vec!["--url", "http://localhost:8899"]);
    }

    #[test]
    fn deploy_cost_sizes_match_loader_v3_state_layouts() {
        let sizes = DeployAllocationSizes::new(167_784, 167_784).unwrap();
        assert_eq!(sizes.program, 36);
        assert_eq!(sizes.programdata, 167_829);
        assert_eq!(sizes.buffer, 167_821);
        assert!(DeployAllocationSizes::new(167_784, 167_783).is_err());
        assert!(DeployAllocationSizes::new(
            MAX_PERMITTED_ACCOUNT_DATA_LEN,
            MAX_PERMITTED_ACCOUNT_DATA_LEN
        )
        .is_err());
    }

    #[test]
    fn deploy_max_len_defaults_to_artifact_and_accepts_both_flag_forms() {
        assert_eq!(parse_deploy_max_len(&[], 123).unwrap(), 123);
        assert_eq!(
            parse_deploy_max_len(&["--max-len".to_string(), "456".to_string()], 123).unwrap(),
            456
        );
        assert_eq!(
            parse_deploy_max_len(&["--max-len=789".to_string()], 123).unwrap(),
            789
        );
        assert!(parse_deploy_max_len(&["--max-len".to_string()], 123).is_err());
        assert!(parse_deploy_max_len(
            &["--max-len=456".to_string(), "--max-len=789".to_string()],
            123
        )
        .is_err());
    }

    #[test]
    fn deploy_cost_quote_keeps_recycled_buffer_out_of_permanent_total() {
        let quote = DeployCostQuote {
            slot: 444_761_169,
            sizes: DeployAllocationSizes::new(167_784, 167_784).unwrap(),
            program_rent: 1_038_612,
            programdata_rent: 1_063_671_681,
            buffer_rent_floor: 1_063_621_017,
        };
        assert_eq!(quote.permanent_rent().unwrap(), 1_064_710_293);
        assert_eq!(
            format_sol(quote.permanent_rent().unwrap()),
            "1.064710293 SOL"
        );
    }

    #[test]
    fn deploy_cost_quote_rejects_total_rent_overflow() {
        let quote = DeployCostQuote {
            slot: 1,
            sizes: DeployAllocationSizes::new(1, 1).unwrap(),
            program_rent: u64::MAX,
            programdata_rent: 1,
            buffer_rent_floor: 1,
        };
        assert_eq!(
            quote.permanent_rent(),
            Err("permanent deployment rent overflowed u64".to_string())
        );
    }

    fn elf_header(flags: u32) -> Vec<u8> {
        let mut header = vec![0u8; 64];
        header[..6].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2, 1]);
        header[48..52].copy_from_slice(&flags.to_le_bytes());
        header
    }

    #[test]
    fn the_format_is_read_from_the_header_flags() {
        assert_eq!(elf_sbpf_version(&elf_header(0)), Some(0));
        assert_eq!(elf_sbpf_version(&elf_header(3)), Some(3));
        // Cut short of the field, a 32-bit class, and bytes that are no ELF.
        assert_eq!(elf_sbpf_version(&elf_header(3)[..51]), None);
        let mut narrow = elf_header(3);
        narrow[4] = 1;
        assert_eq!(elf_sbpf_version(&narrow), None);
        assert_eq!(elf_sbpf_version(b"not a program"), None);
        assert_eq!(elf_sbpf_version(&[]), None);
    }

    #[test]
    fn only_an_active_restriction_refuses_an_older_format() {
        let active = GateStatus::Active(479_952_000);
        for version in 0..3 {
            let reason = format_refusal(version, &active, "mainnet-beta").unwrap();
            assert!(reason.contains(&format!("sBPF v{version}.")));
            assert!(reason.contains("mainnet-beta has refused"));
            assert!(reason.contains("slot 479952000"));
            assert!(reason.contains("--arch v3"));
        }
        assert_eq!(format_refusal(3, &active, "mainnet-beta"), None);
        assert_eq!(format_refusal(4, &active, "mainnet-beta"), None);
        // A key that is absent, pending, or held by another program has
        // restricted nothing.
        for open in [
            GateStatus::NotPresent,
            GateStatus::Pending,
            GateStatus::Unowned,
        ] {
            assert_eq!(format_refusal(0, &open, "localnet"), None);
        }
    }

    #[test]
    fn deploy_quote_honors_supported_commitment_levels() {
        assert_eq!(
            parse_deploy_quote_commitment(None).unwrap(),
            CommitmentConfig::confirmed()
        );
        assert_eq!(
            parse_deploy_quote_commitment(Some("processed")).unwrap(),
            CommitmentConfig::processed()
        );
        assert_eq!(
            parse_deploy_quote_commitment(Some("finalized")).unwrap(),
            CommitmentConfig::finalized()
        );
        assert!(parse_deploy_quote_commitment(Some("root")).is_err());
    }

    #[test]
    fn dump_args_capture_source_interleave_short_and_long() {
        // `-S` short form sets the flag.
        let (_, dump_short) = parse_dump_args(&["-S".to_string()]).unwrap();
        assert!(dump_short.source_interleave);

        // `--source` long form sets the same flag.
        let (_, dump_long) = parse_dump_args(&["--source".to_string()]).unwrap();
        assert!(dump_long.source_interleave);

        // Default leaves it off, and other flags still parse.
        let (common, dump_default) = parse_dump_args(&[
            "--no-build".to_string(),
            "-p".to_string(),
            "vault".to_string(),
            "--out".to_string(),
            "x.txt".to_string(),
        ])
        .unwrap();
        assert!(common.no_build);
        assert_eq!(common.package.as_deref(), Some("vault"));
        assert!(!dump_default.source_interleave);
        assert_eq!(dump_default.out.as_deref(), Some(Path::new("x.txt")));
    }

    #[test]
    fn close_target_requires_exactly_one_target() {
        let mut missing = vec!["--cluster".to_string(), "devnet".to_string()];
        assert!(parse_close_target(&mut missing).is_err());
        assert_eq!(missing, vec!["--cluster", "devnet"]);

        let mut program = vec![
            "--program-id".to_string(),
            "Prog1111111111111111111111111111111111111".to_string(),
            "--cluster".to_string(),
            "devnet".to_string(),
        ];
        assert_eq!(
            parse_close_target(&mut program).unwrap(),
            CloseTarget::Account("Prog1111111111111111111111111111111111111".to_string())
        );
        assert_eq!(program, vec!["--cluster", "devnet"]);

        let mut buffer = vec![
            "--buffer".to_string(),
            "Buf11111111111111111111111111111111111111".to_string(),
        ];
        assert_eq!(
            parse_close_target(&mut buffer).unwrap(),
            CloseTarget::Account("Buf11111111111111111111111111111111111111".to_string())
        );
        assert!(buffer.is_empty());

        let mut all_buffers = vec!["--buffers".to_string(), "--yes".to_string()];
        assert_eq!(
            parse_close_target(&mut all_buffers).unwrap(),
            CloseTarget::Buffers
        );
        assert_eq!(all_buffers, vec!["--yes"]);

        let mut conflicting = vec![
            "--program-id".to_string(),
            "Prog1111111111111111111111111111111111111".to_string(),
            "--buffers".to_string(),
        ];
        assert!(parse_close_target(&mut conflicting).is_err());
    }
}

#[cfg(test)]
mod frame_overflow_tests {
    use super::frame_overflow_lines;

    #[test]
    fn picks_out_the_builder_lines() {
        let stderr = "   Compiling counter v0.1.0\nError: Function entrypoint overflows the maximum allowed frame space by accessing an offset 1088 bytes greater than the maximum of 4096. Estimated function frame size: 5184 bytes.\n    Finished `release` profile\n";
        let lines = frame_overflow_lines(stderr);
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("5184 bytes"));
        assert!(frame_overflow_lines("    Finished `release` profile\n").is_empty());
    }
}
