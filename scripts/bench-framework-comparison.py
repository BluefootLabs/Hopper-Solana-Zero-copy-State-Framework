#!/usr/bin/env python3
"""Build locked sBPF v3 fixtures and measure accepted instructions on Agave 4.5.

Use --peer-checkout for the pinned four-workload Pina grid. The local
Pinocchio reference is optional. --skip-build is for local diagnostics.
Both verifiers use the same rent schedule and charge one execution per call.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import tomllib
from datetime import datetime, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
FIXTURES = REPO / "bench" / "framework-comparison" / "programs"
VERIFIER_PACKAGE = "hopper-framework-verifier"
VERIFIER_BIN = "framework-verifier"
BUILDER = "4.6.0"
PLATFORM_TOOLS = "v1.57"
RENT_PER_BYTE = 2_575  # SIMD-0437, audit/network-2026-12-14/rent.json
AGAVE = "4.5.0"
MOLLUSK = "0.18.1"

# pina's per-fixture program ids (scripts/benchmark-frameworks.ts). Shared by
# every framework so the PDA derivation, and therefore the bump search, is
# identical across rows.
PROGRAM_IDS = {
    "hello": "DCF5KBmtQ9ryDC7mQezKLwuJHem6coVUCmKkw37M9J4A",
    "counter": "GJQcuWrT2f3f4KNuJcXhhwUa1ZQTYbxzzJ1hotzKu8hS",
}

# pina's RELEASE_PROFILE, verbatim.
RELEASE_PROFILE = {
    "CARGO_PROFILE_RELEASE_LTO": "fat",
    "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "1",
    "CARGO_PROFILE_RELEASE_OPT_LEVEL": "3",
    "CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS": "false",
}

# `[disc:u8][bump:u8][count:u64 LE]`, the layout pina calls BUMP_THEN_COUNT.
BUMP_THEN_COUNT = {"size": 10, "discriminator": "01", "bump_offset": 1, "count_offset": 2}
# Hopper's fixed account bound to its address: no header, the same
# `[bump][count]` body. The address derives from a first seed that is the
# word below followed by the layout's eight fingerprint bytes, which the
# program holds as one constant and the driver reads from the ELF.
HOPPER_BOUND = {"size": 9, "bump_offset": 0, "count_offset": 1, "bound_seed": b"counter"}
# The headered account of a layout that declares its seeds: nine-byte
# header, count, then the stored seeds (the authority the address derives
# from) and the bump. Its first byte is the discriminator reserved for
# such layouts.
HOPPER_SEEDED = {"size": 50, "discriminator": "5d", "bump_offset": 49, "count_offset": 9}
# The same layout with no header, created at any bump: count, the stored
# authority, and one final tag. No bump is kept.
HOPPER_TAGGED = {"size": 41, "count_offset": 0, "final_tag": True}

HELLO_LOG = "Hello, Solana!"


def fixture(directory: str, label: str, crate: str, **extra: object) -> dict[str, object]:
    row = {"directory": directory, "label": label, "crate": crate}
    row.update(extra)
    return row


# One entry per framework row, in table order. `crate` is the artifact stem
# (`<crate>.so`). `data` holds the instruction bytes as hex, per instruction.
HOPPER_FIXTURES: dict[str, list[dict[str, object]]] = {
    "hello": [
        fixture(
            "hopper-substrate",
            "Hopper (substrate, sBPFv3)",
            "hello_hopper_substrate",
            arch="v3",
            data={"hello": ""},
        ),
        fixture("hopper", "Hopper (macro, sBPFv3)", "hello_hopper", arch="v3", data={"hello": "00"}),
    ],
    "counter": [
        fixture(
            "hopper-substrate",
            "Hopper (substrate, sBPFv3)",
            "counter_hopper_substrate",
            arch="v3",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            counter_account=BUMP_THEN_COUNT,
        ),
        fixture(
            "hopper",
            "Hopper (macro, sBPFv3)",
            "counter_hopper",
            arch="v3",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            counter_account=HOPPER_BOUND,
        ),
        # The same program with `account-walk`, which turns the account table
        # off: the entrypoint walks the account records, as it has to on a
        # runtime that does not serialize the table.
        fixture(
            "hopper",
            "Hopper (macro, sBPFv3, account walk)",
            "counter_hopper",
            arch="v3",
            features="hopper/account-walk",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            counter_account=HOPPER_BOUND,
        ),
        # The counter with its seeds declared on the account. `initialize`
        # stores the authority it signs the creation with, and `increment`
        # compares the signer with it after the owner and layout checks, so
        # the update hashes nothing. Same instructions, same accounts, same
        # logs. This row keeps the nine-byte header. Creation requires the
        # canonical bump, which is this row's `initialize`: the verifier's
        # authority has a canonical bump of 250, so five higher bumps are
        # each hashed and tested against the curve.
        fixture(
            "hopper-seeded",
            "Hopper (macro, stored seeds, sBPFv3)",
            "counter_hopper_seeded",
            arch="v3",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            counter_account=HOPPER_SEEDED,
        ),
        # The same program with `any_bump` on the layout and no header:
        # creation takes whichever valid bump it is given, as the Pinocchio
        # and Pina programs do, and the account closes with one tag byte.
        fixture(
            "hopper-seeded-any",
            "Hopper (macro, stored seeds, any bump, sBPFv3)",
            "counter_hopper_seeded_any",
            arch="v3",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            counter_account=HOPPER_TAGGED,
        ),
        # That program told the balance to create the account with, where
        # every other row reads the Rent sysvar: `initialize` takes eight more
        # bytes of instruction data. The runtime refuses a transaction that
        # leaves a new account below rent exemption, and the verifier makes
        # that test for every row.
        fixture(
            "hopper-quoted",
            "Hopper (macro, stored seeds, any bump, quoted rent, sBPFv3)",
            "counter_hopper_quoted",
            arch="v3",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            initialize_quotes_rent=True,
            counter_account=HOPPER_SEEDED,
        ),
    ],
}


def artifact_dir(artifacts: Path, row: dict[str, object]) -> Path:
    return artifacts / ("v3-walk" if row.get("features") else "v3")


# pina's pinocchio reference fixtures, when a `--reference-dir` is supplied.
REFERENCE_FIXTURES: dict[str, dict[str, object]] = {
    "hello": fixture(
        "hello", "Pinocchio (pina reference, rebuilt here)", "hello_pinocchio", data={"hello": ""}
    ),
    "counter": fixture(
        "counter",
        "Pinocchio (pina reference, rebuilt here)",
        "counter_pinocchio",
        data={"initialize": "00", "increment": "01"},
        initialize_takes_bump=True,
        counter_account=BUMP_THEN_COUNT,
    ),
}

FRAME_OVERFLOW_MARKER = "overflows the maximum allowed frame space"


def run(cmd: list[str], *, env: dict[str, str] | None = None, cwd: Path | None = None) -> str:
    print("$", " ".join(cmd), flush=True)
    completed = subprocess.run(
        cmd, cwd=cwd, env=env, text=True, capture_output=True, encoding="utf-8", errors="replace"
    )
    if completed.returncode != 0:
        sys.stderr.write(completed.stdout)
        sys.stderr.write(completed.stderr)
        raise SystemExit(f"command failed ({completed.returncode}): {' '.join(cmd)}")
    overflow = [
        line
        for line in (completed.stdout + completed.stderr).splitlines()
        if FRAME_OVERFLOW_MARKER in line or ("Stack offset" in line and "exceeded" in line)
    ]
    if overflow:
        sys.stderr.write("\n".join(overflow) + "\n")
        raise SystemExit(
            "cargo-build-sbf reported a stack frame overflow and still wrote the artifact; "
            f"a fast number from a program with undefined behavior is not a result: {' '.join(cmd)}"
        )
    return completed.stdout


def tool_versions() -> dict[str, str]:
    version = run(["cargo-build-sbf", "--version"]).splitlines()
    if version[0].strip() != f"cargo-build-sbf {BUILDER}":
        raise SystemExit(f"need cargo-build-sbf {BUILDER}, got {version[0]}")
    return {"cargo-build-sbf": version[0].strip(), "platform-tools": PLATFORM_TOOLS,
            "rustc": run(["rustc", "--version"]).strip()}


def check_lock(path: Path) -> None:
    packages = tomllib.loads(path.read_text(encoding="utf-8"))["package"]
    for name, expected in (("mollusk-svm", MOLLUSK), ("solana-program-runtime", AGAVE),
                           ("solana-svm-feature-set", AGAVE), ("solana-bpf-loader-program", AGAVE)):
        actual = [p["version"] for p in packages if p["name"] == name]
        if actual != [expected]:
            raise SystemExit(f"{path}: expected {name} {expected}, got {actual}")


def build_fixture(
    manifest: Path, out_dir: Path, features: str | None = None
) -> None:
    env = dict(os.environ)
    env.update(RELEASE_PROFILE)
    if "HOPPER_SBF_TARGET_DIR" in env:
        env["CARGO_TARGET_DIR"] = env["HOPPER_SBF_TARGET_DIR"]
    cmd = ["cargo-build-sbf", "--tools-version", PLATFORM_TOOLS, "--lto", "--arch", "v3"]
    if "HOPPER_PLATFORM_TOOLS" in env:
        compiler = Path(env["HOPPER_PLATFORM_TOOLS"]) / "rust/bin"
        actual = run([str(compiler / ("rustc.exe" if os.name == "nt" else "rustc")), "--version"])
        if PLATFORM_TOOLS != "v1.57" or "ae660768a" not in actual:
            raise SystemExit(f"unexpected Solana Rust compiler for {PLATFORM_TOOLS}: {actual}")
        env["PATH"] = str(compiler) + os.pathsep + env["PATH"]
        env["RUSTC"] = str(compiler / ("rustc.exe" if os.name == "nt" else "rustc"))
        cmd.append("--no-rustup-override")
    cmd += ["--manifest-path", str(manifest), "--sbf-out-dir", str(out_dir)]
    cmd += ["--", "--locked"]
    if features:
        cmd += ["--features", features]
    run(cmd, env=env)


def target_dir() -> Path:
    """Where cargo puts host artifacts: `CARGO_TARGET_DIR` when set, else `target/`."""
    override = os.environ.get("CARGO_TARGET_DIR")
    if not override:
        return REPO / "target"
    path = Path(override)
    return path if path.is_absolute() else REPO / path


def build_verifier() -> Path:
    run(["cargo", "build", "--locked", "-p", VERIFIER_PACKAGE], cwd=REPO)
    exe = ".exe" if os.name == "nt" else ""
    path = target_dir() / "debug" / f"{VERIFIER_BIN}{exe}"
    if not path.exists():
        raise SystemExit(f"verifier binary missing after build: {path}")
    return path


def elf_digest(path: Path) -> str:
    data = path.read_bytes()
    if (len(data) < 64 or data[:6] != b"\x7fELF\x02\x01"
            or int.from_bytes(data[18:20], "little") != 247  # EM_BPF
            or int.from_bytes(data[48:52], "little") != 3):
        raise ValueError(f"{path} is not an sBPF v3 ELF")
    return hashlib.sha256(data).hexdigest()


def bound_seed(so: Path, word: bytes) -> bytes:
    """The first seed of a layout bound to its address: the word and the
    layout's eight fingerprint bytes, one constant in the program."""
    data = so.read_bytes()
    at = data.find(word)
    if at < 0 or data.find(word, at + 1) >= 0:
        raise SystemExit(f"{so.name}: expected the seed word {word!r} once in the ELF")
    return data[at:at + len(word) + 8]


def measure(verifier: Path, case: str, so: Path, row: dict[str, object]) -> dict[str, object]:
    data = row["data"]  # type: ignore[index]
    cmd = [str(verifier), "--so", str(so), "--program-id", PROGRAM_IDS[case], "--case", case]
    if case == "hello":
        cmd += ["--hello-data", data["hello"], "--expect-log", HELLO_LOG]  # type: ignore[index]
    else:
        layout = row["counter_account"]  # type: ignore[index]
        cmd += [
            "--initialize-data",
            data["initialize"],  # type: ignore[index]
            "--increment-data",
            data["increment"],  # type: ignore[index]
            "--account-size",
            str(layout["size"]),  # type: ignore[index]
            "--count-offset",
            str(layout["count_offset"]),  # type: ignore[index]
        ]
        # A layout with no header stores no discriminator, and one that
        # stores its seeds without `keep_bump` stores no bump.
        if "discriminator" in layout:  # type: ignore[operator]
            cmd += ["--account-discriminator", layout["discriminator"]]  # type: ignore[index]
        if "bump_offset" in layout:  # type: ignore[operator]
            cmd += ["--bump-offset", str(layout["bump_offset"])]  # type: ignore[index]
        else:
            cmd.append("--bump-absent")
        if layout.get("final_tag"):  # type: ignore[union-attr]
            cmd.append("--final-tag")
        if "bound_seed" in layout:  # type: ignore[operator]
            cmd += ["--counter-seed", bound_seed(so, layout["bound_seed"]).hex()]  # type: ignore[index]
        if row.get("initialize_takes_bump"):
            cmd.append("--initialize-takes-bump")
        if row.get("initialize_quotes_rent"):
            cmd.append("--initialize-quotes-rent")
    report = json.loads(run(cmd))
    result = {"label": row["label"], "bytes": report["bytes"], "so": so.name,
              "elf_sha256": elf_digest(so)}
    for step in report["instructions"]:
        if not step["ok"]:
            raise SystemExit(f"{row['label']} {case}: step {step['name']} failed")
        result[step["name"]] = step["compute_units"]
    if case == "counter":
        result["account_size"] = report["account_size"]
        result["minimum_lamports"] = report["minimum_lamports"]
    return result


RESULTS_JSON = "bench/framework-comparison/results/results.json"
BASELINE = REPO / "audit/header-forms-2026-12-16"


def v3_counter_table(results: dict) -> str:
    table = ["| PDA counter, sBPF v3 | Program bytes | Create CU | Update CU | Account bytes | Rent (lamports) |",
             "|---|---:|---:|---:|---:|---:|"]
    for row in results["counter"]:
        label = row["label"].replace(", sBPFv3", "")
        table.append(f"| {label} | {row['bytes']:,} | {row['initialize']:,} | {row['increment']:,} | "
                     f"{row['account_size']:,} | {row['minimum_lamports']:,} |")
    return "\n".join(table)


def hello_table(results: dict) -> str:
    table = ["| Hello, sBPF v3 | Program bytes | CU |", "|---|---:|---:|"]
    for row in results["hello"]:
        label = row["label"].replace(", sBPFv3", "")
        table.append(f"| {label} | {row['bytes']:,} | {row['hello']:,} |")
    return "\n".join(table)


def render_markdown(results: dict) -> str:
    return "\n".join([
        "# Framework comparison", "",
        f"{results['generated']} · sBPF v3 · Agave {results['agave']} · Mollusk {results['mollusk']}",
        f"{results['toolchain']['cargo-build-sbf']} · platform-tools {results['toolchain']['platform-tools']} · {results['toolchain']['rustc']}",
        f"Rent uses {results['lamports_per_byte']:,} lamports per byte including 128 bytes of overhead.",
        "", hello_table(results), "", v3_counter_table(results), "",
        "The Pinocchio reference logs hello without checking an instruction tag. The Hopper macro checks it.",
        "Stored seeds add a 32-byte authority. Quoted rent adds eight instruction bytes and still checks the balance.",
        "Account walk reads consecutive account records instead of the runtime pointer table.", "",
    ])


def check_doc_tables(out: Path) -> int:
    results = json.loads((out / "results.json").read_bytes())
    failed = False
    for name in ("BENCHMARKS.md", "docs/FROM_PINOCCHIO.md", "docs/WHY_HOPPER.md"):
        doc = (REPO / name).read_text(encoding="utf-8")
        for table in (hello_table(results), v3_counter_table(results)):
            if table not in doc:
                print(f"{name} needs this measured table:\n{table}", file=sys.stderr)
                failed = True
    if v3_counter_table(results) not in (REPO / "README.md").read_text(encoding="utf-8"):
        print("README.md needs the measured sBPF v3 counter table", file=sys.stderr)
        failed = True
    return int(failed)


def committed_results() -> dict[str, object] | None:
    """The results.json at HEAD, the ratchet baseline; None when it does not exist there."""
    completed = subprocess.run(
        ["git", "show", f"HEAD:{RESULTS_JSON}"], cwd=REPO, text=True, capture_output=True, encoding="utf-8"
    )
    if completed.returncode != 0:
        return None
    return json.loads(completed.stdout)


def ratchet(results: dict[str, object], baseline: dict[str, object] | None) -> list[str]:
    """Check coverage, CU, executable size and persistent account cost.

    Same rule as Pina's compute-unit CI policy: any unapproved increase on a
    same-outcome instruction fails, so a change that costs more must say so
    (`--allow-regression`) and record why. The peer grid checks all four workloads separately.
    """
    if baseline is None:
        return []
    lines: list[str] = []
    for case in HOPPER_FIXTURES:
        before = {row["label"]: row for row in baseline.get(case, []) if row.get("source") == "measured here" and row.get("arch") != "v0"}
        after = {row["label"]: row for row in results.get(case, []) if row.get("source") == "measured here" and row.get("arch") == "v3"}
        for label, old in before.items():
            if label not in after:
                lines.append(f"{case} / {label}: missing measured row")
                continue
            row = after[label]
            for column in ("bytes", "hello", "initialize", "increment", "account_size", "minimum_lamports"):
                if column not in old:
                    continue
                if column not in row:
                    lines.append(f"{case} / {label}: missing {column}")
                elif row[column] > old[column]:
                    lines.append(f"{case} / {label} / {column}: {old[column]} -> {row[column]}")
    return lines


def local_regressions(results: dict, committed: dict | None) -> list[str]:
    """Keep gains from the last full run even when HEAD has older local variants."""
    retained = json.loads((BASELINE / "results.json").read_bytes())
    return list(dict.fromkeys(ratchet(results, retained) + ratchet(results, committed)))


def prepare_observer(checkout: Path, scratch: Path) -> Path:
    """Instrument the pinned verifier without editing the peer checkout."""
    source = checkout / "benchmarks/framework-comparison/verifier/src/main.rs"
    template = FIXTURES.parent / "observer"
    (scratch / "src").mkdir(parents=True)
    shutil.copyfile(template / "Cargo.toml.in", scratch / "Cargo.toml")
    shutil.copyfile(template / "Cargo.lock", scratch / "Cargo.lock")
    shutil.copytree(REPO / "tools/mollusk-message-compat", scratch / "compat")
    code = source.read_text(encoding="utf8").replace(".sysvars.rent", ".rent()")
    init = "let mut mollusk = Mollusk::default();"
    if code.count(init) != 1:
        raise ValueError("upstream VM initialization changed")
    code = code.replace(init, init + f" mollusk.sysvars_mut().rent.lamports_per_byte = {RENT_PER_BYTE};")
    # A counter bound to its address derives from a first seed that ends
    # in its layout's fingerprint. The recipe passes that seed for such a
    # row, and every other row derives as the peer wrote it.
    derivation = "Pubkey::find_program_address(&[COUNTER_SEED, AUTHORITY_SEED.as_ref()], &program_id);"
    if code.count(derivation) != 1:
        raise ValueError("upstream counter derivation changed")
    code = code.replace(
        derivation,
        "{ let seed = std::env::var(\"OBSERVER_COUNTER_SEED\").ok().map(|hex| decode_hex(&hex));\n"
        "Pubkey::find_program_address(&[seed.as_deref().unwrap_or(COUNTER_SEED), "
        "AUTHORITY_SEED.as_ref()], &program_id) };",
    )
    for role, variable, marker in [
        ("counter", "counter_account", 'find_account(&initialize_result, &counter, "initialize");'),
        ("vault", "vault_acc", 'find_account(&init_res, &vault, "vault initialize");'),
        ("treasury", "treasury_acc", 'find_account(&res, &treasury, "init_treasury");'),
        ("member", "member1_pda_acc", 'find_account(&res, &member1_pda, "add_member(1)");'),
        ("proposal", "proposal0_acc", 'find_account(&res, &proposal0_pda, "create_proposal");'),
    ]:
        if code.count(marker) != 1:
            raise ValueError(f"upstream {role} observation point changed")
        observation = (
            f'assert_eq!({variable}.owner, program_id);\n'
            f'let size = {variable}.data.len();\n'
            f'eprintln!("LAYOUT {role} {{size}} {{}}", mollusk.rent().minimum_balance(size));'
        )
        code = code.replace(marker, marker + "\n" + observation)
    (scratch / "src/main.rs").write_text(code, encoding="utf8")
    return scratch / "Cargo.toml"


def build_grid(checkout: Path, out: Path) -> None:
    rows = []
    for case in ("hello", "counter", "vault", "treasury"):
        for peer in ("hopper", "pinocchio", "quasar", "anchor_v1", "anchor_v2", "pina", "pina-alt"):
            folder = "pina" if peer == "pina-alt" else peer
            root = FIXTURES if peer == "hopper" else checkout / "benchmarks/framework-comparison/programs"
            manifest = root / case / folder / "Cargo.toml"
            lock = REPO / "Cargo.lock" if peer == "hopper" else manifest.with_name("Cargo.lock")
            dest = out / "grid" / case / peer
            dest.mkdir(parents=True, exist_ok=True)
            features = []
            if peer == "pina-alt":
                features = ["benchmark-unchecked" if case == "hello" else "simd-0312"]
            build_fixture(manifest, dest, ",".join(features))
            elf = dest / f"{case}_{folder}.so"
            rows.append(dict(case=case, framework=peer, ok=True, features=features,
                             lockSha256=hashlib.sha256(lock.read_bytes()).hexdigest(),
                             bytes=elf.stat().st_size, sha256=elf_digest(elf)))
    (out / "builds.json").write_text(json.dumps(rows, indent=2) + "\n", encoding="utf8")


def measure_peer_grid(checkout: Path, out: Path, skip_build: bool, allow_regression: bool) -> dict[str, str]:
    recipe = REPO / "audit" / "framework-baseline-2026-12-11"
    pinned = "565bfc4e43bc8714601a31ea748a5f4c18e58ca9"
    revision = run(["git", "rev-parse", "HEAD"], cwd=checkout).strip()
    if revision != pinned or run(["git", "status", "--porcelain"], cwd=checkout).strip():
        raise SystemExit(f"the peer grid needs a clean Pina checkout at {pinned}")
    observer = target_dir() / "debug" / ("peer-observer.exe" if os.name == "nt" else "peer-observer")
    check_lock(FIXTURES.parent / "observer/Cargo.lock")
    with tempfile.TemporaryDirectory(dir=out) as staging:
        manifest = prepare_observer(checkout, Path(staging))
        run(["cargo", "build", "--locked", "--manifest-path", str(manifest)],
            env=dict(os.environ, CARGO_TARGET_DIR=str(target_dir())))
    if not skip_build:
        build_grid(checkout, out)
    command = [sys.executable, str(recipe / "measure.py"), str(observer), str(out / "grid"), str(out / "flows.json")]
    command += ["--hopper-header-bytes", str(HOPPER_BOUND["bump_offset"])]
    if not allow_regression:
        command += ["--baseline", str(BASELINE / "flows.json")]
    run(command)
    if run(["git", "rev-parse", "HEAD"], cwd=checkout).strip() != pinned or run(
        ["git", "status", "--porcelain"], cwd=checkout
    ).strip():
        raise SystemExit("the peer checkout changed during the comparison")
    return {"fixture_commit": pinned, "flows": "flows.json",
            "flows_sha256": hashlib.sha256((out / "flows.json").read_bytes()).hexdigest()}


def verify_grid(out: Path, results: dict) -> None:
    builds = json.loads((out / "builds.json").read_bytes())
    flows = json.loads((out / "flows.json").read_bytes())
    check_observations(builds, flows, results)
    for row in builds:
        case, peer = row["case"], row["framework"]
        [elf] = (out / "grid" / case / peer).glob("*.so")
        if row["sha256"] != elf_digest(elf):
            raise SystemExit(f"{case}/{peer} build hash changed")


def check_observations(builds: list[dict], flows: list[dict], results: dict) -> None:
    binaries = {(r["case"], r["framework"]): (r["sha256"], r["bytes"]) for r in builds}
    if len(binaries) != 28 or len(builds) != 28 or len(flows) != 28:
        raise SystemExit("incomplete framework grid")
    for row in flows:
        case, peer = row["case"], row["framework"]
        if binaries.pop((case, peer), None) != (row["sha256"], row["bytes"]):
            raise SystemExit(f"{case}/{peer} differs from its build record")
        if not row["instructions"] or not all(s["ok"] for s in row["instructions"]):
            raise SystemExit(f"{case}/{peer} did not complete")
        for layout in row["layouts"].values():
            if layout["minimumLamports"] != (layout["bytes"] + 128) * RENT_PER_BYTE:
                raise SystemExit(f"{case}/{peer} measured a different rent schedule")
        if peer == "hopper" and case in HOPPER_FIXTURES:
            [control] = [r for r in results[case] if r["label"] == "Hopper (macro, sBPFv3)"]
            if control["elf_sha256"] != row["sha256"] or any(
                control[s["name"]] != s["compute_units"] for s in row["instructions"]
            ):
                raise SystemExit(f"{case} differs between the two verifiers")
            if case == "counter" and row["layouts"]["counter"]["bytes"] != control["account_size"]:
                raise SystemExit("the two verifiers disagree about counter size")


def main() -> int:
    global PLATFORM_TOOLS
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--platform-tools", choices=("v1.57", "v1.58"), default=PLATFORM_TOOLS,
                        help="select the retained compiler or the v1.58 comparison")
    parser.add_argument("--out", default=str(REPO / "bench" / "framework-comparison" / "results"))
    parser.add_argument("--peer-checkout", type=Path,
                        help="also run the pinned four-workload grid against a local Pina checkout")
    parser.add_argument("--check-docs", action="store_true", help="check guide tables against results.json without building")
    parser.add_argument(
        "--reference-dir",
        type=Path,
        help="pina's pinocchio fixtures (hello/, counter/) to rebuild as the cross-check",
    )
    parser.add_argument("--no-reference", action="store_true", help="skip the pinocchio cross-check rows")
    parser.add_argument("--skip-build", action="store_true", help="reuse the .so files already in --out")
    parser.add_argument("--require-clean", action="store_true", help="require committed source and rebuilt artifacts")
    parser.add_argument(
        "--allow-regression",
        action="store_true",
        help="record a diagnostic run even when costs exceed the retained or committed measurements",
    )
    args = parser.parse_args()
    PLATFORM_TOOLS = args.platform_tools
    if args.check_docs:
        return check_doc_tables(Path(args.out))
    if not args.peer_checkout and not args.reference_dir:
        args.reference_dir = FIXTURES.parent / "reference"
    if args.peer_checkout and not args.reference_dir:
        args.reference_dir = args.peer_checkout.resolve() / "benchmarks/framework-comparison/programs"
        for case, ref in REFERENCE_FIXTURES.items():
            ref["directory"] = f"{case}/pinocchio"
    if args.no_reference:
        args.reference_dir = None
    elif not args.reference_dir or not (args.reference_dir / str(REFERENCE_FIXTURES["counter"]["directory"]) / "Cargo.toml").is_file():
        raise SystemExit(
            f"pina's pinocchio fixtures are not in {args.reference_dir}. "
            "pass --peer-checkout with the pinned Pina checkout, or use --reference-dir. "
            "--no-reference leaves the cross-check rows out."
        )

    versions = tool_versions()
    check_lock(REPO / "Cargo.lock")
    source_commit = run(["git", "rev-parse", "HEAD"], cwd=REPO).strip()
    source_status = run(["git", "status", "--porcelain"], cwd=REPO)
    if args.require_clean and (source_status.strip() or args.skip_build):
        raise SystemExit("--require-clean needs a clean source tree and cannot reuse --skip-build artifacts")

    out = Path(args.out).resolve()
    artifacts = out / "sbf"
    artifacts.mkdir(parents=True, exist_ok=True)

    if not args.skip_build:
        built: set[tuple[Path, str | None, str | None]] = set()
        for case, rows in HOPPER_FIXTURES.items():
            for row in rows:
                manifest = FIXTURES / case / str(row["directory"]) / "Cargo.toml"
                arch = row.get("arch")
                features = row.get("features")
                if (manifest, arch, features) in built:
                    continue
                built.add((manifest, arch, features))
                build_fixture(manifest, artifact_dir(artifacts, row), features)
        if args.reference_dir:
            for case, row in REFERENCE_FIXTURES.items():
                manifest = Path(args.reference_dir) / str(row["directory"]) / "Cargo.toml"
                build_fixture(manifest, artifacts)

    verifier = build_verifier()

    results: dict[str, object] = {
        "generated": datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
        "toolchain": versions,
        "mollusk": MOLLUSK,
        "agave": AGAVE,
        "lamports_per_byte": RENT_PER_BYTE,
        "release_profile": RELEASE_PROFILE,
        "program_ids": PROGRAM_IDS,
        "source_commit": source_commit,
        "source_tree_clean": not bool(source_status.strip()),
        "build_mode": "reused, source binding unverified" if args.skip_build else "rebuilt",
        "lockfile_sha256": hashlib.sha256((REPO / "Cargo.lock").read_bytes()).hexdigest(),
    }

    for case, rows in HOPPER_FIXTURES.items():
        table: list[dict[str, object]] = []
        for row in rows:
            so = artifact_dir(artifacts, row) / f"{row['crate']}.so"
            measured = measure(verifier, case, so, row)
            measured["source"] = "measured here"
            measured["arch"] = "v3"
            table.append(measured)
        if args.reference_dir:
            row = REFERENCE_FIXTURES[case]
            so = artifacts / f"{row['crate']}.so"
            measured = measure(verifier, case, so, row)
            measured["arch"] = "v3"
            measured["source"] = "measured here (cross-check)"
            table.append(measured)
        results[case] = table

    for row in results["counter"]:
        if row["minimum_lamports"] != (row["account_size"] + 128) * RENT_PER_BYTE:
            raise SystemExit("the local verifier used a different rent schedule")
    if args.peer_checkout:
        results["peer_grid"] = measure_peer_grid(args.peer_checkout.resolve(), out, args.skip_build, args.allow_regression)
        verify_grid(out, results)
    if (run(["git", "rev-parse", "HEAD"], cwd=REPO).strip() != source_commit
            or run(["git", "status", "--porcelain"], cwd=REPO) != source_status):
        raise SystemExit("source changed during benchmark capture; no results published")
    regressions = local_regressions(results, committed_results())
    for line in regressions:
        sys.stderr.write(f"regression: {line}\n")
    if regressions and not args.allow_regression:
        raise SystemExit(
            "a Hopper row regressed against the retained or committed results. Review the change and rerun "
            "with --allow-regression to publish it deliberately"
        )
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    (out / "RESULTS.txt").write_text(render_markdown(results), encoding="utf-8")
    print(render_markdown(results))
    return 0


if __name__ == "__main__":
    sys.exit(main())
