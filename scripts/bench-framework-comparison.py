#!/usr/bin/env python3
"""Build and measure Hopper's hello and counter programs.

The programs under `bench/framework-comparison/programs/` are Hopper's own:
a hello and a PDA counter, each written once on the raw tier and once with
the framework. Hello and counter are also the two workloads pina
(https://github.com/pina-rs/pina) measures for Pina, Pinocchio, Quasar and
Anchor, so this driver uses pina's build recipe and check contract and the
Hopper rows can be read next to that published table:

* release profile injected through the same environment variables pina's
  `scripts/benchmark-frameworks.ts` sets (`lto = "fat"`, `codegen-units = 1`,
  `opt-level = 3`, `overflow-checks = false`), plus `cargo build-sbf --lto`;
* the same fixed program ids and instruction bytes, with each program's
  account layout handed to the verifier
  (`bench/framework-comparison/verifier`), which checks the resulting state;
* the same observable work: hello logs one line, and each counter
  instruction logs one line, as every program in pina's table does;
* size is the whole `.so` in bytes, compute units are one Mollusk run per
  instruction, no warmup, no averaging.

Usage:

    py -3.12 scripts/bench-framework-comparison.py [--out bench/framework-comparison/results]
                                                   [--reference-dir <dir>] [--skip-build]

`--reference-dir` points at a directory holding pina's own pinocchio fixtures
(`hello/` and `counter/`, each a detached crate) and builds and measures them
with the identical recipe. The fixtures are pina's and are not kept in this
repository: bench/framework-comparison/README.md says where they come from. That cross-check is how the verifier is proven to
reproduce pina's published pinocchio numbers on this toolchain before any
Hopper number is trusted.

The script writes `<out>/results.json` and `<out>/RESULTS.txt`. It exits
non-zero if any fixture fails to build or fails its functional checks, if the
builder reported a stack frame overflow, or if a Hopper row costs more CU or
bytes than the results.json committed at HEAD (pass `--allow-regression` to
publish such a change deliberately).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import subprocess
import sys
import tempfile
from datetime import datetime, timezone
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]
FIXTURES = REPO / "bench" / "framework-comparison" / "programs"
VERIFIER_PACKAGE = "hopper-framework-verifier"
VERIFIER_BIN = "framework-verifier"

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
# Hopper's headered account: 16-byte universal header (discriminator at byte
# 0) then the same `[bump][count]` body.
HOPPER_HEADERED = {"size": 25, "discriminator": "01", "bump_offset": 16, "count_offset": 17}
# The headered account of a layout that declares its seeds: header, count,
# then the stored seeds (the authority the address derives from) and the
# bump. Its first byte is the discriminator reserved for such layouts.
HOPPER_SEEDED = {"size": 57, "discriminator": "5d", "bump_offset": 56, "count_offset": 16}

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
            "Hopper (substrate)",
            "hello_hopper_substrate",
            data={"hello": ""},
        ),
        fixture("hopper", "Hopper (macro)", "hello_hopper", data={"hello": "00"}),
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
            "Hopper (substrate)",
            "counter_hopper_substrate",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            counter_account=BUMP_THEN_COUNT,
        ),
        fixture(
            "hopper",
            "Hopper (macro)",
            "counter_hopper",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            counter_account=HOPPER_HEADERED,
        ),
        # The same two programs built as sBPFv3 (`cargo build-sbf --arch v3`),
        # the only format SIMD-0500 will accept for new deployments once it
        # activates (expected November 2026). Measured, not assumed.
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
            counter_account=HOPPER_HEADERED,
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
            counter_account=HOPPER_HEADERED,
        ),
        # The counter with its seeds declared on the account. `initialize`
        # stores the authority it signs the creation with, and `increment`
        # compares the signer with it after the owner and layout checks, so
        # the update hashes nothing. Same instructions, same accounts, same
        # logs; the account is 32 bytes larger. Creation requires the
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
        # The same program with `any_bump` on the layout: creation takes whichever valid
        # bump it is given, as the Pinocchio and Pina programs do.
        fixture(
            "hopper-seeded-any",
            "Hopper (macro, stored seeds, any bump, sBPFv3)",
            "counter_hopper_seeded_any",
            arch="v3",
            data={"initialize": "00", "increment": "01"},
            initialize_takes_bump=True,
            counter_account=HOPPER_SEEDED,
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
    """Where a row's `.so` lives: `sbf/` for v0 rows, `sbf/<arch>/` otherwise,
    and `sbf/<arch>-walk/` for a row built with extra features."""
    arch = row.get("arch")
    if row.get("features"):
        return artifacts / f"{arch or 'v0'}-walk"
    return artifacts / str(arch) if arch else artifacts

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

# pina's published table, copied from docs/src/framework-comparison.md at
# pina commit d09c6f379fbf34345515f05ffdc819444ea8ab21 (the page last changed
# in 7e87b9a2ca4f). Reproduced here so the rendered table is complete; every
# number in this block is pina's, not ours. pina builds these rows as sBPF v3
# with platform-tools v1.58 (`cargo build-sbf --tools-version v1.58 --arch v3
# --lto`), so they are read next to the sBPF v3 rows measured here.
PINA_PUBLISHED_COMMIT = "d09c6f379fbf34345515f05ffdc819444ea8ab21"
PINA_PUBLISHED = {
    "hello": [
        {"label": "Pina 0.25.1", "bytes": 1560, "hello": 130},
        {"label": "Pina 0.25.1 (unchecked hello)", "bytes": 1352, "hello": 112},
        {"label": "Pinocchio 0.12.0 (hand-written)", "bytes": 3160, "hello": 111},
        {"label": "Quasar (rev 5d6adbb)", "bytes": 1880, "hello": 119},
        {"label": "Anchor v1 1.2.2", "bytes": 67832, "hello": 362},
        {"label": "Anchor v2 (lang-v2, 2.0.0-rc.4)", "bytes": 3136, "hello": 158},
    ],
    "counter": [
        {"label": "Pina 0.25.1", "bytes": 5384, "initialize": 1496, "increment": 346},
        {"label": "Pina 0.25.1 (SIMD-0312)", "bytes": 5056, "initialize": 1505, "increment": 346},
        {"label": "Pinocchio 0.12.0 (hand-written)", "bytes": 6504, "initialize": 1489, "increment": 1719},
        {"label": "Quasar (rev 5d6adbb)", "bytes": 12040, "initialize": 3471, "increment": 338},
        {"label": "Anchor v1 1.2.2", "bytes": 148880, "initialize": 12601, "increment": 2814},
        {"label": "Anchor v2 (lang-v2, 2.0.0-rc.4)", "bytes": 9408, "initialize": 3557, "increment": 640},
    ],
}
PINA_PINOCCHIO_BYTES = {"hello": 3160, "counter": 6504}


# `cargo-build-sbf` prints this, keeps the artifact, and exits 0. A frame past
# the 4,096-byte SBF stack frame is undefined behavior on chain, so it fails
# the run here (Pina's `program-size.md` documents the same silent exit).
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
        if FRAME_OVERFLOW_MARKER in line
    ]
    if overflow:
        sys.stderr.write("\n".join(overflow) + "\n")
        raise SystemExit(
            "cargo-build-sbf reported a stack frame overflow and still wrote the artifact; "
            f"a fast number from a program with undefined behavior is not a result: {' '.join(cmd)}"
        )
    return completed.stdout


def tool_versions() -> dict[str, str]:
    versions = {}
    for name, cmd in {
        "cargo-build-sbf": ["cargo", "build-sbf", "--version"],
        "rustc": ["rustc", "--version"],
    }.items():
        try:
            out = subprocess.run(cmd, text=True, capture_output=True, encoding="utf-8").stdout
            versions[name] = " ".join(out.split())
        except OSError as error:
            versions[name] = f"unavailable ({error})"
    return versions


def build_fixture(
    manifest: Path, out_dir: Path, arch: str | None = None, features: str | None = None
) -> None:
    env = dict(os.environ)
    env.update(RELEASE_PROFILE)
    cmd = ["cargo", "build-sbf", "--tools-version", "v1.57", "--lto", "--arch", arch or "v0"]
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
    run(["cargo", "build", "--locked", "--release", "-p", VERIFIER_PACKAGE], cwd=REPO)
    exe = ".exe" if platform.system() == "Windows" else ""
    path = target_dir() / "release" / f"{VERIFIER_BIN}{exe}"
    if not path.exists():
        raise SystemExit(f"verifier binary missing after build: {path}")
    return path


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
            "--account-discriminator",
            layout["discriminator"],  # type: ignore[index]
            "--bump-offset",
            str(layout["bump_offset"]),  # type: ignore[index]
            "--count-offset",
            str(layout["count_offset"]),  # type: ignore[index]
        ]
        if row.get("initialize_takes_bump"):
            cmd.append("--initialize-takes-bump")
        if row.get("initialize_quotes_rent"):
            cmd.append("--initialize-quotes-rent")
    report = json.loads(run(cmd))
    result = {"label": row["label"], "bytes": report["bytes"], "so": so.name,
              "elf_sha256": hashlib.sha256(so.read_bytes()).hexdigest()}
    for step in report["instructions"]:
        if not step["ok"]:
            raise SystemExit(f"{row['label']} {case}: step {step['name']} failed")
        result[step["name"]] = step["compute_units"]
    if case == "counter":
        result["account_size"] = report["account_size"]
        result["minimum_lamports"] = report["minimum_lamports"]
    return result


def pct(bytes_: int, base: int) -> str:
    delta = (bytes_ - base) / base * 100
    sign = "+" if delta >= 0 else "-"
    return f"{sign}{abs(delta):.0f}%"


def render_markdown(results: dict[str, object]) -> str:
    versions = results["toolchain"]  # type: ignore[index]
    lines = [
        "# Hello and counter: Hopper next to other frameworks",
        "",
        f"Generated {results['generated']} by `scripts/bench-framework-comparison.py`.",
        "",
        "The Hopper programs are Hopper's own, written once on the raw tier and",
        "once with the framework. They are built with the release recipe and",
        "checked under the contract of pina's `benchmarks/framework-comparison`,",
        "so the rows can be read next to pina's table. Size is the whole `.so`;",
        "compute units are one Mollusk run per instruction.",
        "",
        "Rows marked `measured here` were built and run on this machine:",
        "",
        f"- `{versions['cargo-build-sbf']}`",
        f"- `{versions['rustc']}`",
        f"- Mollusk {results['mollusk']}",
        f"- Source `{results['source_commit']}`; clean tree: `{results['source_tree_clean']}`",
        f"- Artifact build mode: `{results['build_mode']}`; ELF and lockfile SHA-256 hashes in `results.json`",
        "",
        "Rows marked `pina published` are copied from pina's",
        "`docs/src/framework-comparison.md` at pina commit",
        f"`{PINA_PUBLISHED_COMMIT[:12]}`, with the versions pina names. They were built",
        "with pina's toolchain, not this one. The rebuilt Pinocchio reference row,",
        "when present, is the cross-check: it is pina's hand-written Pinocchio",
        "program (unmodified, from pina commit `aa81c8d1d581`, see the fixture",
        "note in `../README.md`) built and measured here, so the gap between it and",
        "the published Pinocchio row is the toolchain delta to keep in mind when",
        "reading the Hopper rows.",
        "",
    ]

    hello = results["hello"]  # type: ignore[index]
    lines += [
        "## Hello world",
        "",
        "| Framework | Source | Size (bytes) | `hello` CU | vs Pinocchio size |",
        "| --- | --- | ---: | ---: | ---: |",
    ]
    for row in hello:  # type: ignore[union-attr]
        lines.append(
            f"| {row['label']} | {row['source']} | {row['bytes']:,} | {row['hello']:,} | "
            f"{pct(row['bytes'], PINA_PINOCCHIO_BYTES['hello'])} |"
        )

    counter = results["counter"]  # type: ignore[index]
    lines += [
        "",
        "## Counter",
        "",
        "| Framework | Source | Size (bytes) | `initialize` CU | `increment` CU | Account bytes | Rent-exempt lamports | vs Pinocchio size |",
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for row in counter:  # type: ignore[union-attr]
        lines.append(
            f"| {row['label']} | {row['source']} | {row['bytes']:,} | {row['initialize']:,} | "
            f"{row['increment']:,} | {row.get('account_size', '')} | "
            f"{row.get('minimum_lamports', '')} | {pct(row['bytes'], PINA_PINOCCHIO_BYTES['counter'])} |"
        )

    lines += [
        "",
        "## Reading the counter rows",
        "",
        "- The `sBPFv3` rows are the same two programs built with",
        "  `cargo build-sbf --arch v3`, the format a new deployment uses: since",
        "  December 2026 mainnet-beta, devnet and testnet all refuse sBPF v0",
        "  through v2 at deployment and at upgrade (`docs/SOLANA_NETWORK.md`).",
        "  pina's published rows are sBPF v3 as well, so read them next to",
        "  these. The other rows are built with `--arch v0`. The verifier runs",
        "  both under the same Mollusk.",
        "- Every Hopper framework row takes its account slice from the pointer",
        "  table the loader writes after the program id (`simd-0449`, a default",
        "  feature) and walks no account record, so its entry cost does not",
        "  grow with the number of accounts. The table is serialized on",
        "  mainnet-beta, devnet and testnet. The `account walk` row is the same",
        "  program with `account-walk`, for a runtime that does not serialize",
        "  it. A program whose instructions take at most one account, like the",
        "  hello program, walks in every build: its one record sits at a fixed",
        "  offset, which costs less than finding the table.",
        "- `Hopper (substrate)` is the raw tier: `fast_entrypoint!`, which takes",
        "  the accounts from the same table and walks no record, with a",
        "  10-byte `#[hopper::state(compact, disc = 1)]` account,",
        "  `[disc][bump][count]`. It creates the account with",
        "  `CreateAccountAllowPrefund`, which lamports sent to the address",
        "  beforehand cannot block, and `increment` checks the address with one",
        "  SHA-256 under the stored bump after the owner and layout checks.",
        "- `Hopper (macro)` is `#[derive(Accounts)]` plus `#[program]`: `init`,",
        "  `payer`, `seeds`, `bump = <arg>` on `initialize`, `bump = stored` on",
        "  `increment`. The account carries Hopper's 16-byte universal header, so",
        "  it is 25 bytes; Anchor's row has the same caveat at 24 bytes. The",
        "  verifier is told the offsets and checks the same post-state.",
        "- Both Hopper rows, like Quasar's, check the PDA with SHA-256 and no",
        "  curve check once the account is known to be one the program created.",
        "  The hand-written Pinocchio row runs the full derivation syscall on",
        "  every `increment`, which is most of its cost there.",
        "- The `stored seeds` rows are the same counter with its seeds declared",
        "  on the account (`seeds = [SEED, authority: Address]`). `initialize`",
        "  signs the creation with them and stores the authority and the bump",
        "  in a block after the fields that no mutable borrow of the layout",
        "  covers, and `increment` compares the signer with the stored",
        "  authority after the owner and layout checks, where the other rows",
        "  hash. The account is 57 bytes: header, count, authority, bump.",
        "  The bump is the last byte and is never zero, so an account that was",
        "  cut short and grew back is refused. Instructions, accounts and logs",
        "  are the same.",
        "- The first of them requires the canonical bump at creation, as Quasar",
        "  and Anchor do by searching for it. Checking a supplied bump costs",
        "  nothing when it is 255 and one hash and one curve test for each",
        "  higher bump otherwise. The verifier's authority has a canonical bump",
        "  of 250, so this row pays for five. The `any bump` rows accept",
        "  whichever valid bump they are given, as Pinocchio and Pina do.",
        "- The `quoted rent` row is told the balance to create the account with",
        "  in eight more bytes of instruction data, where every other row reads",
        "  the Rent sysvar. The runtime refuses a transaction that leaves a new",
        "  account below rent exemption; the verifier makes that test for every",
        "  row. Read its `initialize` next to the row above it, not next to a",
        "  program that reads the sysvar.",
        "- Every program logs one line per counter instruction.",
        "- The pinned Anchor fixture disables default features and enables",
        "  `alloc`; its row does not include the default `guardrails` feature.",
        "- Pinocchio and Pina take the bump from instruction data; Quasar and",
        "  Anchor search for it on chain inside `initialize`. Both Hopper rows",
        "  take it from instruction data.",
        "",
    ]
    return "\n".join(lines)


RESULTS_JSON = "bench/framework-comparison/results/results.json"


# The sBPF v3 counter table the guides quote: the label each row is shown
# under, and the results.json row it reads.
V3_COUNTER_ROWS = (
    ("Hopper, seeds on the account, any bump, balance quoted", "Hopper (macro, stored seeds, any bump, quoted rent, sBPFv3)"),
    ("Hopper, seeds on the account, any bump", "Hopper (macro, stored seeds, any bump, sBPFv3)"),
    ("Hopper, seeds on the account, canonical bump", "Hopper (macro, stored seeds, sBPFv3)"),
    ("Hopper, address hashed", "Hopper (macro, sBPFv3)"),
    ("Hopper raw", "Hopper (substrate, sBPFv3)"),
    ("Pina 0.25.1, published", "Pina 0.25.1"),
    ("Pina 0.25.1 with SIMD-0312, published", "Pina 0.25.1 (SIMD-0312)"),
    ("Quasar, published", "Quasar (rev 5d6adbb)"),
    ("Anchor v2 rc.4, published", "Anchor v2 (lang-v2, 2.0.0-rc.4)"),
    ("Pinocchio 0.12.0 by hand, published", "Pinocchio 0.12.0 (hand-written)"),
)


def v3_counter_table(results: dict[str, object]) -> str:
    rows = {row["label"]: row for row in results["counter"]}
    missing = [label for _, label in V3_COUNTER_ROWS if label not in rows]
    if missing:
        raise SystemExit("the v3 counter table needs rows " + ", ".join(missing))
    table = ["| PDA counter, sBPF v3 | Program size | Create | Update |", "|---|---:|---:|---:|"]
    for name, label in V3_COUNTER_ROWS:
        row = rows[label]
        table.append(f"| {name} | {row['bytes']:,} B | {row['initialize']:,} CU | {row['increment']:,} CU |")
    return "\n".join(table)


def check_doc_tables(out: Path) -> int:
    """Check the tables the developer guides quote against results.json: the
    sBPF v0 three-column table and the sBPF v3 counter table."""
    results = json.loads((out / "results.json").read_text(encoding="utf-8"))
    labels = (REFERENCE_FIXTURES["hello"]["label"], "Hopper (substrate)", "Hopper (macro)")
    table = [
        f"| Local Mollusk run, {results['generated'][:10]} (sBPF v0) | Hand-written Pinocchio | Hopper raw | Hopper framework |",
        "|---|---:|---:|---:|",
    ]
    for case, title, template in (
        ("hello", "Hello world", "{hello:,} CU, {bytes:,} B"),
        ("counter", "PDA counter, create", "{initialize:,} CU"),
        ("counter", "PDA counter, update", "{increment:,} CU"),
        ("counter", "PDA counter, program size", "{bytes:,} B"),
    ):
        rows = {row["label"]: row for row in results[case]}
        if any(label not in rows for label in labels):
            raise SystemExit(f"{case} documentation needs both Hopper rows and the rebuilt Pinocchio reference")
        cells = [title, *(template.format_map(rows[label]) for label in labels)]
        table.append("| " + " | ".join(cells) + " |")

    v0 = "\n".join(table)
    v3 = v3_counter_table(results)
    expectations = (
        ("BENCHMARKS.md", (v0, v3)),
        ("docs/FROM_PINOCCHIO.md", (v0,)),
        ("docs/WHY_HOPPER.md", (v0, v3)),
        ("README.md", (v3,)),
    )
    stale = [
        guide
        for guide, tables in expectations
        if any(table not in (REPO / guide).read_text(encoding="utf-8") for table in tables)
    ]
    if stale:
        print("Stale benchmark tables in " + ", ".join(stale), file=sys.stderr)
        print(v0, file=sys.stderr)
        print(v3, file=sys.stderr)
        return 1
    print(f"All {len(expectations)} developer guides' tables match {out / 'results.json'}")
    return 0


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
    (`--allow-regression`) and record why. Peer rows are published values and
    are not compared.
    """
    if baseline is None:
        return []
    lines: list[str] = []
    for case in HOPPER_FIXTURES:
        before = {row["label"]: row for row in baseline.get(case, []) if row.get("source") == "measured here"}
        after = {row["label"]: row for row in results.get(case, []) if row.get("source") == "measured here"}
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


def measure_peer_grid(checkout: Path, out: Path, skip_build: bool, allow_regression: bool) -> dict[str, str]:
    recipe = REPO / "audit" / "framework-baseline-2026-12-11"
    pinned = "7e49c7dde4b2b0d937c02507296e8bee00a1e954"
    revision = run(["git", "rev-parse", "HEAD"], cwd=checkout).strip()
    if revision != pinned or run(["git", "status", "--porcelain"], cwd=checkout).strip():
        raise SystemExit(f"the peer grid needs a clean Pina checkout at {pinned}")
    observer_target = target_dir() / "pina-observer"
    observer = observer_target / "release" / ("framework-verifier.exe" if os.name == "nt" else "framework-verifier")
    if not skip_build:
        run([sys.executable, str(recipe / "build.py"), str(REPO), str(checkout), str(out)],
            env=dict(os.environ, CARGO_TARGET_DIR=str(target_dir())))
        with tempfile.TemporaryDirectory(dir=out) as staging:
            run([sys.executable, str(recipe / "observe-layouts.py"), str(checkout), str(Path(staging) / "verifier")],
                env=dict(os.environ, CARGO_TARGET_DIR=str(observer_target)))
    command = [sys.executable, str(recipe / "measure.py"), str(observer), str(out / "grid"), str(out / "flows.json")]
    if not allow_regression:
        command += ["--baseline", str(recipe / "verified-flows.json")]
    run(command)
    if run(["git", "rev-parse", "HEAD"], cwd=checkout).strip() != pinned or run(
        ["git", "status", "--porcelain"], cwd=checkout
    ).strip():
        raise SystemExit("the peer checkout changed during the comparison")
    return {"fixture_commit": pinned, "flows": "flows.json",
            "flows_sha256": hashlib.sha256((out / "flows.json").read_bytes()).hexdigest()}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", default=str(REPO / "bench" / "framework-comparison" / "results"))
    parser.add_argument("--peer-checkout", type=Path,
                        help="also run the pinned four-workload grid against a local Pina checkout")
    parser.add_argument("--check-docs", action="store_true", help="check guide tables against results.json without building")
    parser.add_argument(
        "--reference-dir",
        default=str(REPO / "bench" / "framework-comparison" / "reference"),
        help="pina's pinocchio fixtures (hello/, counter/) to rebuild as the cross-check",
    )
    parser.add_argument("--no-reference", action="store_true", help="skip the pinocchio cross-check rows")
    parser.add_argument("--skip-build", action="store_true", help="reuse the .so files already in --out")
    parser.add_argument("--require-clean", action="store_true", help="require committed source and rebuilt artifacts")
    parser.add_argument(
        "--allow-regression",
        action="store_true",
        help="publish results even when a Hopper row costs more CU or bytes than the committed results.json",
    )
    args = parser.parse_args()
    if args.check_docs:
        return check_doc_tables(Path(args.out))
    if args.no_reference:
        args.reference_dir = None
    elif not (Path(args.reference_dir) / "counter" / "Cargo.toml").is_file():
        raise SystemExit(
            f"pina's pinocchio fixtures are not in {args.reference_dir}. "
            "bench/framework-comparison/README.md says where to copy them from; "
            "--no-reference leaves the cross-check rows out."
        )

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
                build_fixture(manifest, artifact_dir(artifacts, row), arch, features)
        if args.reference_dir:
            for case, row in REFERENCE_FIXTURES.items():
                manifest = Path(args.reference_dir) / str(row["directory"]) / "Cargo.toml"
                build_fixture(manifest, artifacts)

    verifier = build_verifier()

    mollusk = "unknown"
    lock = (REPO / "Cargo.lock").read_text(encoding="utf-8").splitlines()
    for index, line in enumerate(lock):
        if line.strip() == 'name = "mollusk-svm"' and index + 1 < len(lock):
            mollusk = lock[index + 1].split('"')[1]
            break

    results: dict[str, object] = {
        "generated": datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M UTC"),
        "toolchain": tool_versions(),
        "mollusk": mollusk,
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
            measured["arch"] = row.get("arch", "v0")
            table.append(measured)
        if args.reference_dir:
            row = REFERENCE_FIXTURES[case]
            so = artifacts / f"{row['crate']}.so"
            measured = measure(verifier, case, so, row)
            measured["source"] = "measured here (cross-check)"
            table.append(measured)
        for published in PINA_PUBLISHED[case]:
            table.append({**published, "source": "pina published"})
        results[case] = table

    if args.peer_checkout:
        results["peer_grid"] = measure_peer_grid(args.peer_checkout.resolve(), out, args.skip_build, args.allow_regression)
    if (run(["git", "rev-parse", "HEAD"], cwd=REPO).strip() != source_commit
            or run(["git", "status", "--porcelain"], cwd=REPO) != source_status):
        raise SystemExit("source changed during benchmark capture; no results published")
    regressions = ratchet(results, committed_results())
    for line in regressions:
        sys.stderr.write(f"regression: {line}\n")
    if regressions and not args.allow_regression:
        raise SystemExit(
            "a Hopper row costs more than the committed results.json; review the change and rerun "
            "with --allow-regression to publish it deliberately"
        )
    (out / "results.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf-8")
    (out / "RESULTS.txt").write_text(render_markdown(results), encoding="utf-8")
    print(render_markdown(results))
    return 0


if __name__ == "__main__":
    sys.exit(main())
