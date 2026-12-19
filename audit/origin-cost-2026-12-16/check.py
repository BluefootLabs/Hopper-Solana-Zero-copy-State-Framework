"""Replay the managed fixtures, then exercise every bump against the SDK."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
BEFORE = HERE.parent / "managed-origin-2026-12-16"
managed = runpy.run_path(str(BEFORE / "check.py"))
read = managed["read"]


def check_guide(out):
    """Compile the managed vault, fixture and upgrade, then the legacy example alone."""
    assert Path.cwd() == (out / "sources").resolve()
    replay = runpy.run_path(str(BEFORE / "replay.py"))
    guide = (ROOT / "docs/WRITING_HOPPER_PROGRAMS.md").read_text(encoding="utf-8")
    section = guide.split("## Managed layouts for new PDAs", 1)[1]
    managed_code, legacy = section.split("#### Upgrading a headerless account", 1)
    start, fixture, upgrade = re.findall(r"```rust\n(.*?)```", managed_code, re.S)
    original = re.search(r"```rust\n(.*?)```", legacy, re.S).group(1)
    path = replay["fixture"]("vault") / "src/lib.rs"
    previous = path.read_bytes()
    setup = "fn fixture() -> ProgramResult {\n" + fixture + "assert!(body <= data.len()); Ok(())\n}"
    try:
        for example in (start + "\n" + setup + "\n" + upgrade, original):
            path.write_text(example, encoding="utf-8")
            replay["driver"]["run"](["cargo", "test", "--locked", "--lib", "-p", "vault-hopper", "--no-run"])
    finally:
        path.write_bytes(previous)


def curve_matrix(out):
    replay = runpy.run_path(str(BEFORE / "replay.py"))
    assert Path.cwd() == (out / "sources").resolve()
    test = Path("bench/framework-comparison/verifier/tests/vault_fixture_sbf.rs")
    with test.open("a", encoding="utf-8") as dest:
        dest.write("\n" + (HERE / "curve.rs").read_text(encoding="utf-8"))
    rows = {}
    for flow in ("direct", "staged"):
        env = dict(os.environ, HOPPER_VAULT_FIXTURE_SBF=str(out / "vault/vault_hopper.so"),
                   HOPPER_PROBE_SBF=str(out / "inspection/vault_hopper.so"),
                   HOPPER_UPGRADE_SBF=str(out / flow / "vault_hopper.so"))
        result = replay["driver"]["run"]([
            "cargo", "test", "--locked", "-p", "hopper-framework-verifier", "--features", "header0",
            "--test", "vault_fixture_sbf", "origin_curve_matrix", "--", "--ignored", "--nocapture",
        ], env=env)
        row, = re.findall(r"curve matrix ([{].*[}])", result)
        rows[flow] = json.loads(row)
        print(flow, rows[flow])
    replay["helpers"]["write_json"](out / "curve.json", rows)


def verify(folder):
    old = read(BEFORE / "report.json")
    new = read(folder / "report.json")
    for field in ("tools", "fixtures", "firstSeeds"):
        assert old[field] == new[field], field
    assert read(folder / "diagnostics.json") == read(BEFORE / "diagnostics.json")
    results = read(folder / "curve.json")
    assert set(results) == {"direct", "staged"}
    for name, counts in results.items():
        assert counts == {"onCurve": 123, "offCurve": 132, "zeroRefused": 1}
        left, right = (row["migration"][name] for row in (old, new))
        assert right["bytes"] <= left["bytes"], name
        assert right["vm"]["initializeCu"] <= left["vm"]["initializeCu"]
        assert right["vm"]["address"] == left["vm"]["address"]
        for prev, now in zip(left["vm"]["flows"], right["vm"]["flows"], strict=True):
            if now["migrated"]:
                assert now["upgradeCu"] <= prev["upgradeCu"]
            assert prev | {"upgradeCu": now["upgradeCu"]} == now
    assert new["migration"]["direct"]["bytes"] < old["migration"]["direct"]["bytes"]
    prev, now = old["inspection"], new["inspection"]
    assert now["bytes"] <= prev["bytes"]
    assert now["vm"]["proofCu"] < prev["vm"]["proofCu"]
    assert prev["vm"] | {"proofCu": now["vm"]["proofCu"]} == now["vm"]
    return managed["verify"](new)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--grid", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--peer-checkout", type=Path)
    parser.add_argument("--source", action="store_true")
    args = parser.parse_args()
    if args.grid:
        managed["baseline"]["replay"](args.grid.resolve())
    if args.source:
        for file, digest in read(HERE / "verification.json")["sourceSha256LF"].items():
            assert hashlib.sha256((ROOT / file).read_bytes().replace(b"\r\n", b"\n")).hexdigest() == digest, file
    if args.out:
        out = args.out.resolve()
        if args.peer_checkout:
            runpy.run_path(str(BEFORE / "replay.py"))["replay"](out, args.peer_checkout.resolve())
            curve_matrix(out)
            check_guide(out)
        verify(out)
        for name in ("curve.json", "report.json", "diagnostics.json"):
            assert read(out / name) == read(HERE / name), name
    elif args.peer_checkout:
        parser.error("--peer-checkout requires a fresh --out")
    assert verify(HERE) == (BEFORE / "scorecard.md").read_text(encoding="utf-8")
    print("Ordinary and managed scorecards preserved. Origin and migration checks passed.")


if __name__ == "__main__":
    main()
