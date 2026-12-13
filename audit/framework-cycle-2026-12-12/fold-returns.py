"""Compare ordinary and return-folded deployment copies across the measured peers."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def only_image(directory):
    [path] = directory.glob("*.so")
    return path


def measure(observer, image, arguments):
    result = subprocess.run([observer, "--so", image, *arguments], capture_output=True, text=True, check=True)
    flow = json.loads(result.stdout)
    assert flow["bytes"] == image.stat().st_size and all(step["ok"] for step in flow["instructions"])
    layouts = {}
    for line in result.stderr.splitlines():
        if line.startswith("LAYOUT "):
            _, name, size, minimum = line.split()
            layouts[name] = dict(bytes=int(size), minimumLamports=int(minimum))
    return flow["instructions"], layouts


def run():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cli", type=Path)
    parser.add_argument("observer", type=Path)
    parser.add_argument("release_grid", type=Path)
    parser.add_argument("branches", type=Path)
    parser.add_argument("typhoon_release", type=Path)
    parser.add_argument("output", type=Path)
    opts = parser.parse_args()
    here = Path(__file__).resolve().parent
    prior = here.parent / "framework-cycle-2026-12-11"
    releases = read(prior / "flows.json")
    by_case = {(row["case"], row["framework"]): row for row in releases}
    jobs = [(row, row["framework"], only_image(opts.release_grid / row["case"] / row["framework"]),
             row["args"], row["sha256"]) for row in releases]
    typhoon = read(prior / "typhoon-v0.3.0.json")
    for row in read(prior / "branch-flows.json"):
        peer, case = row["peer"], row["case"]
        framework = {"Quasar master": "quasar", "Anchor v2 anchor-next": "anchor_v2",
                     "anchor_v1": "anchor_v1"}.get(peer)
        args = by_case[case, framework]["args"] if framework else typhoon["args"]
        label = "Anchor 1 master" if peer == "anchor_v1" else peer
        jobs.append((row, label, only_image(opts.branches / peer / case), args, row["elfSha256"]))
    jobs.append((typhoon, typhoon["peer"], opts.typhoon_release, typhoon["args"], typhoon["elfSha256"]))
    results = []
    for row, peer, image, args, expected_hash in jobs:
        case = row["case"]
        assert digest(image) == expected_hash
        paths = {}
        measurements = {}
        for mode in ["packed", "folded"]:
            destination = opts.output / mode / "grid" / case / peer / image.name
            destination.parent.mkdir(parents=True, exist_ok=True)
            flags = ["--fold-returns"] if mode == "folded" else []
            subprocess.run([opts.cli, "pack", *flags, image, destination], capture_output=True, check=True)
            steps, layouts = measure(opts.observer, destination, args)
            assert layouts == row["layouts"], (case, peer, layouts)
            paths[mode] = destination
            measurements[mode] = steps
        assert measurements["packed"] == row["instructions"]
        assert paths["packed"].stat().st_size == paths["folded"].stat().st_size
        before, after = measurements["packed"], measurements["folded"]
        assert [s["name"] for s in before] == [s["name"] for s in after]
        assert all(b["compute_units"] <= a["compute_units"] for a,b in zip(before, after)), (case,peer)
        results.append(dict(case=case, peer=peer, inputSha256=expected_hash, inputBytes=row["bytes"],
                            deployedBytes=paths["folded"].stat().st_size, args=args, layouts=row["layouts"],
                            packedSha256=digest(paths["packed"]), foldedSha256=digest(paths["folded"]),
                            instructions=[dict(name=a["name"], packedCu=a["compute_units"], foldedCu=b["compute_units"])
                                          for a,b in zip(before, after)]))
        print(case, peer, flush=True)
    (opts.output / "results.json").write_text(json.dumps(dict(
        cliSha256=digest(opts.cli), observerSha256=digest(opts.observer), rows=results),indent=2)+"\n",encoding="utf-8")


if __name__ == "__main__":
    run()
