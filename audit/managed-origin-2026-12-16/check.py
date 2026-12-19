"""Verify the ordinary and managed results and render a per-peer CU and rent table."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
baseline = runpy.run_path(str(HERE.parent / "header-review-2026-12-16/check.py"))


def read(path):
    return json.loads(path.read_bytes())


def verify(report):
    cases = baseline["compare"]()
    for case, new in report["fixtures"].items():
        rows = cases[case]
        old = rows[0][1]
        assert old["instructions"] == new["instructions"], case
        assert old["layouts"] == new["layouts"], case
        assert new["bytes"] < min(row[1]["bytes"] for row in rows[1:]), case
        rows[0] = ("Hopper", new, None)
    assert set(report["fixtures"]) == {"counter", "vault", "treasury"}
    staged, direct = (report["migration"][name] for name in ("staged", "direct"))
    assert staged["bytes"] > direct["bytes"]
    assert staged["vm"]["initializeCu"] > direct["vm"]["initializeCu"]
    assert staged["vm"]["address"] == direct["vm"]["address"] == report["inspection"]["vm"]["address"]
    assert report["inspection"]["vm"]["refusals"] == 72
    for previous, current in zip(staged["vm"]["flows"], direct["vm"]["flows"], strict=True):
        assert previous["refusals"] == current["refusals"] == 200
        assert current["bytes"] == 49 and current["rent"] == 455775
        if current["migrated"]:
            assert current["upgradeCu"] < previous["upgradeCu"]
        assert previous | {"upgradeCu": current["upgradeCu"]} == current
    return baseline["render"](cases, 1).replace(
        "# Compiler output", "# Managed compiler output"
    ).replace(
        "[Compiler output](scorecard.md) · [Deployment copies](packed.md)",
        "[Managed measurements](report.json) · [Ordinary compiler output](../header-review-2026-12-16/scorecard.md)"
    ).replace(
        "The first seven rows per program are the pinned grid.",
        "The first seven rows per program use the pinned grid with the managed Hopper builds for counter, vault and treasury. Hello is unchanged."
    ).replace(" Deployment results are retained by source ELF hash.", "")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--grid", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--source", action="store_true")
    args = parser.parse_args()
    if args.grid:
        baseline["replay"](args.grid)
    if args.source:
        for file, digest in read(HERE / "verification.json")["sourceSha256LF"].items():
            assert hashlib.sha256((ROOT / file).read_bytes().replace(b"\r\n", b"\n")).hexdigest() == digest, file
    report = read(HERE / "report.json")
    if args.out:
        assert read(args.out / "report.json") == report
        assert read(args.out / "diagnostics.json") == read(HERE / "diagnostics.json")
    content = verify(report)
    if args.write:
        (HERE / "scorecard.md").write_text(content, encoding="utf-8", newline="\n")
    assert (HERE / "scorecard.md").read_text(encoding="utf-8") == content
    print("Managed fixtures match all 16 stateful instruction costs and five account sizes.")
