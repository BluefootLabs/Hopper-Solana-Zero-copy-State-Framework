"""Verify the additional tag builds and replay the r2 option in both deployment modes."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import runpy
import subprocess


def read(path):
    return json.loads(path.read_bytes())


def digest(path):
    return sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("lab", "verifier", "cli", "pina", "typhoon", "r2"):
        parser.add_argument("--" + key, type=Path, required=True)
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    dec11 = here.parent / "framework-cycle-2026-12-11"
    dec12 = here.parent / "framework-cycle-2026-12-12"
    compare = runpy.run_path(str(dec12 / "fold-returns.py"))["measure"]
    receipt = read(dec12 / "compact-headers.json")
    assert digest(args.verifier) == receipt["observerSha256"]
    assert digest(args.cli) == receipt["cliSha256"]
    pins = read(here / "refs.json")
    assert len(pins["peers"]) == 8 and all(p["measuredRefsMatch"] and p["defaultBranchMatches"]
                                           for p in pins["peers"])
    by_case = {(r["case"], r["framework"]): r for r in read(dec11 / "flows.json")}
    tag = read(args.pina / "builds.json")
    assert len(tag) == 8 and tag == read(here.parent / "framework-baseline-2026-12-11/pina-release.json")
    results = []
    for r in tag:
        case, peer = r["case"], r["framework"]
        original = by_case[case, peer]
        [path] = (args.pina / "grid" / case / peer).glob("*.so")
        assert digest(path) == r["sha256"] == original["sha256"]
        steps, layouts = compare(args.verifier, path, original["args"])
        assert (steps, layouts) == (original["instructions"], original["layouts"])
        results.append(dict(r, instructions=steps, layouts=layouts))
    typhoon = read(dec11 / "typhoon-v0.3.0.json")
    assert digest(args.typhoon) == typhoon["elfSha256"]
    steps, layouts = compare(args.verifier, args.typhoon, typhoon["args"])
    assert steps == typhoon["instructions"] and layouts == typhoon["layouts"]
    out = {"cliSha256": digest(args.cli), "verifierSha256": digest(args.verifier),
           "pinaTag": results, "typhoonTag": typhoon, "r2Deployments": []}
    args.lab.mkdir(exist_ok=True, parents=True)
    inputs = read(args.r2 / "r2.json")
    assert len(inputs["rows"]) == 5
    for row in inputs["rows"]:
        [original] = (args.r2 / row["case"]).glob("*.so")
        assert digest(original) == row["sha256"]
        record = {"case": row["case"], "inputSha256": row["sha256"], "layouts": row["layouts"]}
        for mode in ("packed", "folded"):
            dest = args.lab / (row["case"] + "-" + mode + ".so")
            flags = ["--fold-returns"] if mode == "folded" else []
            subprocess.run([args.cli, "pack", "--compact-headers", *flags, original, dest],
                           check=True, capture_output=True)
            instructions, layouts = compare(args.verifier, dest, row["args"])
            assert layouts == row["layouts"]
            for before, after in zip(row["instructions"], instructions, strict=True):
                assert before["name"] == after["name"] and after["compute_units"] <= before["compute_units"]
            if mode == "packed":
                assert instructions == row["instructions"]
            record[mode] = dict(bytes=dest.stat().st_size, sha256=digest(dest), instructions=instructions)
        out["r2Deployments"].append(record)
    (args.lab / "extra.json").write_text(json.dumps(out, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
