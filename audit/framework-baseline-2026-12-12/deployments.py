"""Run the release, branch, Typhoon and alternate-entrypoint images through the same packer."""
from pathlib import Path
import argparse
import json
import runpy
import subprocess

HERE = Path(__file__).resolve().parent
CYCLE = HERE.parent / "framework-cycle-2026-12-12"
helpers = runpy.run_path(str(CYCLE / "fold-returns.py"))
measure, read, digest = (helpers[key] for key in ("measure", "read", "digest"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("cli", "verifier", "release", "branches", "typhoon", "r2", "output"):
        parser.add_argument("--" + key, type=Path, required=True)
    args = parser.parse_args()
    images = {}
    for directory in [args.release / "grid", args.branches, args.typhoon, args.r2]:
        for path in directory.rglob("*.so"):
            images[digest(path)] = path
    fixtures = read(CYCLE / "deployment-flows.json")["rows"]
    release = read(args.release / "flows.json")
    assert len(release) == 28
    for f in fixtures:
        current = [r for r in release if r["framework"] == f["peer"] and r["case"] == f["case"]]
        if current:
            [row] = current
            assert row["args"] == f["args"] and row["layouts"] == f["layouts"]
            if row["framework"] != "hopper":
                assert row["sha256"] == f["inputSha256"]
            f["inputSha256"] = row["sha256"]
            f["expected"] = row["instructions"]
        else:
            f["expected"] = [dict(name=s["name"], compute_units=s["packedCu"], ok=True)
                             for s in f["instructions"]]
    for r in read(HERE / "r2.json")["rows"]:
        fixtures.append(dict(case=r["case"], peer="pinocchio-r2", inputSha256=r["sha256"],
                             layouts=r["layouts"], args=r["args"], expected=r["instructions"]))
    assert len(fixtures) == 47
    prior = read(CYCLE / "compact-headers.json")
    assert digest(args.cli) == prior["cliSha256"] and digest(args.verifier) == prior["observerSha256"]
    old = {(r["case"], r["peer"]): r for r in prior["comparison"]}
    args.output.mkdir(parents=True, exist_ok=True)
    rows = []
    for i, f in enumerate(fixtures):
        image = images[f["inputSha256"]]
        row = {k: f[k] for k in ("case", "peer", "inputSha256", "layouts")}
        for mode in ("packed", "folded"):
            flags = ["--fold-returns"] if mode == "folded" else []
            output = args.output / f"{i}-{mode}.so"
            subprocess.run([args.cli, "pack", "--compact-headers", *flags, image, output],
                           capture_output=True, check=True)
            steps, layouts = measure(args.verifier, output, f["args"])
            assert layouts == f["layouts"]
            if mode == "packed":
                assert steps == f["expected"], (row, steps)
            ref = old.get((row["case"], row["peer"]))
            if ref:
                control = ref[mode]
                if row["peer"] != "hopper":
                    assert digest(output) == control["compactSha256"]
                for a, b in zip(control["instructions"], steps, strict=True):
                    assert a["name"] == b["name"] and b["compute_units"] <= a["compute_units"], (row, a, b)
            row[mode] = dict(bytes=output.stat().st_size, sha256=digest(output), instructions=steps)
        assert row["folded"]["bytes"] == row["packed"]["bytes"]
        rows.append(row)
    result = dict(cliSha256=digest(args.cli), observerSha256=digest(args.verifier), rows=rows)
    (args.output / "deployments.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf8")
    print(len(rows), "images per mode,", sum(len(r["folded"]["instructions"]) for r in rows), "calls per mode")


if __name__ == "__main__":
    main()
