"""Rebuild the deployment locks and the two same-tag controls in a fresh directory."""
import argparse
import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import re
import runpy
import shutil
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PROGRAMS = Path("bench/framework-comparison/programs")
LAYOUTS = {
    "counter": "Counter",
    "vault": "Vault",
    "treasury": "Treasury, Member, Proposal, ProposalWide",
}
DRIVER = runpy.run_path(str(ROOT / "scripts/bench-framework-comparison.py"))


def sha(data):
    return hashlib.sha256(data).hexdigest()


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")


def fixture(case):
    return PROGRAMS / case / "hopper"


def copy_sources(folder):
    # Keep the user's checkout and comparison fixtures untouched.
    paths = subprocess.check_output([
        "git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--",
        "Cargo.toml", "Cargo.lock", "README.md", "rust-toolchain.toml",
        "crates", "bench", "examples", "fuzz", "scripts", "src", "tests", "tools",
    ], cwd=ROOT).decode().split("\0")
    folder.mkdir(parents=True)
    for path in paths:
        if path and (ROOT / path).is_file():
            target = folder / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / path, target)


def export(*cases):
    args = ["cargo", "test", "--locked", "--lib"]
    for case in cases:
        args += ["-p", case + "-hopper"]
    output = DRIVER["run"](args + ["--", "__hopper_print_manifest", "--nocapture", "--test-threads=1"])
    rows = re.findall(r"<<<hopper-manifest-json-begin>>>(.*?)<<<hopper-manifest-json-end>>>", output, re.S)
    manifests = {r["name"].removesuffix("-hopper"): r for r in map(json.loads, rows)}
    assert set(manifests) == set(cases)
    return manifests


def main(out):
    copy_sources(out / "sources")
    os.chdir(out / "sources")
    DRIVER["tool_versions"]()
    DRIVER["check_lock"](Path("Cargo.lock"))
    grid = json.loads((HERE.parent / "header-forms-2026-12-16/builds.json").read_text())
    control = {r["case"]: r for r in grid if r["framework"] == "hopper"}
    report = {"manifests": {}, "images": {}, "compiles": {}}
    source = {c: fixture(c) / "src/lib.rs" for c in LAYOUTS}
    original = {c: p.read_text(encoding="utf-8") for c, p in source.items()}
    for case, names in LAYOUTS.items():
        source[case].write_text(original[case] + "\n#[cfg(test)]\n" +
            f"hopper::program_manifest! {{ program = {case}_program, layouts = [{names}] }}\n",
            encoding="utf-8")
    live = export(*LAYOUTS)
    for case, data in live.items():
        assert [row["name"] for row in data["layouts"]] == LAYOUTS[case].split(", ")
        write_json(fixture(case) / "live.json", data)
        report["manifests"][case] = sha(json.dumps(data, sort_keys=True).encode())
    renamed = source["vault"].read_text(encoding="utf-8").replace(
        "pub deposits: u64", "pub rewards: u64").replace(".vault.deposits.", ".vault.rewards.")
    source["vault"].write_text(renamed, encoding="utf-8")
    other = export("vault")["vault"]
    write_json(out / "renamed.json", other)
    old, new = [m["layouts"][0] for m in (live["vault"], other)]
    assert (old["layoutId"], new["layoutId"]) == ("40bddebdd2342f6e", "c09e550c732ae0f0")
    for row in (old, new):
        assert (row["totalSize"], row["finalTag"]) == (49, 128)

    def build(label, case, error=None):
        log = io.StringIO()
        failed = False
        with contextlib.redirect_stderr(log), contextlib.redirect_stdout(log):
            try:
                DRIVER["build_fixture"](fixture(case) / "Cargo.toml", out / label)
            except SystemExit as exc:
                print(exc)
                failed = True
        text = log.getvalue()
        (out / (label + ".log")).write_text(text, encoding="utf-8")
        if failed != bool(error) or error and error not in text:
            raise RuntimeError(f"{label} gave an unexpected result\n{text[-1500:]}")
        print(label, error or "accepted", flush=True)
        report["compiles"][label] = error or "accepted"
        if not failed:
            path = out / label / f"{case}_hopper.so"
            elf = path.read_bytes()
            report["images"][label] = {"bytes": len(elf), "sha256": sha(elf)}
            if label != "renamed":
                assert sha(elf) == control[case]["sha256"]
            return path

    def lock(text):
        attr = '#[program(profile = "tiny")]'
        assert text.count(attr) == 1
        return text.replace(attr, '#[program(profile = "tiny", layout_lock = "live.json")]')

    alternate = build("renamed", "vault")
    for case, text in original.items():
        source[case].write_text(lock(text), encoding="utf-8")
    for case in LAYOUTS:
        build(case, case)
    change = "layout_lock: `{}` changed or is absent"
    source["vault"].write_text(lock(renamed), encoding="utf-8")
    build("same-tag", "vault", change.format("Vault"))
    source["vault"].write_text(lock(original["vault"]), encoding="utf-8")
    moved = lock(original["counter"]).replace('bind = b"counter"', 'bind = b"tally"')
    source["counter"].write_text(moved, encoding="utf-8")
    build("moved-counter", "counter", change.format("Counter"))
    source["counter"].write_text(lock(original["counter"]), encoding="utf-8")
    treasury = live["treasury"]
    for name in ("ProposalWide", "Proposal"):
        remaining = [r for r in treasury["layouts"] if r["name"] != name]
        write_json(fixture("treasury") / "live.json", {**treasury, "layouts": remaining})
        build("omit-" + name, "treasury", "needs both widths in the saved manifest")
    write_json(fixture("treasury") / "live.json", treasury)
    before = build("unchanged", "vault")
    # Change only the file included by the attribute. Leave the Rust source untouched.
    write_json(fixture("vault") / "live.json", other)
    build("file-only", "vault", change.format("Vault"))
    write_json(fixture("vault") / "live.json", live["vault"])
    restored = build("restored", "vault")
    assert restored.read_bytes() == before.read_bytes()
    output = DRIVER["run"]([
        "cargo", "test", "--locked", "-p", "hopper-framework-verifier", "--features", "header0",
        "--test", "vault_fixture_sbf", "same_tag_across_vault_builds", "--",
        "--ignored", "--nocapture",
    ], env=dict(os.environ, HOPPER_VAULT_FIXTURE_SBF=str(before), HOPPER_VAULT_RENAMED_SBF=str(alternate)))
    report["deposits"] = [json.loads(s) for s in re.findall(r"vault replay (\{.*\})", output)]
    assert len(report["deposits"]) == 3
    write_json(out / "replay.json", report)
    receipt = HERE / "replay.json"
    if receipt.exists():
        assert report == json.loads(receipt.read_text(encoding="utf-8"))
    print("Verified the compiler results, ELF hashes and three deposits.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path, help="new output directory outside the source tree")
    main(parser.parse_args().out.resolve())
