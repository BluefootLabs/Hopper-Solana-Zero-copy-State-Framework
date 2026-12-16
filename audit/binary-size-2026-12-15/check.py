"""Check the archived binaries, instruction costs, layouts and negative cases."""
import hashlib
import json
import runpy
from pathlib import Path

HERE = Path(__file__).resolve().parent
CONTROL = HERE.parent / "fixed-header-2026-12-15"
DRIVER = runpy.run_path(str(HERE.parents[1] / "scripts/bench-framework-comparison.py"))


def read(path):
    return json.loads(path.read_bytes())


def check_builds(folder):
    results = read(folder / "results.json")
    flows = folder / "flows.json"
    assert hashlib.sha256(flows.read_bytes()).hexdigest() == results["peer_grid"]["flows_sha256"]
    DRIVER["check_observations"](read(folder / "builds.json"), read(flows), results)
    return {(r["case"], r["framework"]): r for r in read(flows)}


def compare(folder):
    old = check_builds(folder)
    new = check_builds(HERE)
    assert old.keys() == new.keys()
    for key, row in new.items():
        prev = old[key]
        if key[1] != "hopper":
            assert row == prev, key
            continue
        assert row["bytes"] <= prev["bytes"], key
        assert row["layouts"] == prev["layouts"], key
        for a, b in zip(prev["instructions"], row["instructions"], strict=True):
            assert a["name"] == b["name"] and a["ok"] and b["ok"]
            assert b["compute_units"] <= a["compute_units"], (key, b)
    issues = DRIVER["ratchet"](read(HERE / "results.json"), read(folder / "results.json"))
    assert not issues, issues


def check_replays():
    original = read(HERE / "controls.json")
    candidate = read(HERE / "replays.json")
    for kind, count in [("counter", 38), ("vault", 32)]:
        assert len(candidate[kind]) == count
        for a, b in zip(original[kind], candidate[kind], strict=True):
            assert b["candidateCu"] <= b["controlCu"]
            assert dict(b, candidateCu=b["controlCu"]) == a
    gates = read(HERE / "gates.json")
    base = gates["control"]
    for tag in read(HERE / "verification.json")["programs"]["acceptedGateRuns"]:
        current = gates[tag]
        assert len(current["cases"]) == 37
        assert current["cases"].keys() == base["cases"].keys()
        assert current["programs"].keys() == base["programs"].keys()
        for label, cu in current["cases"].items():
            assert cu <= base["cases"][label], label
        for key, program in current["programs"].items():
            assert program["bytes"] <= base["programs"][key]["bytes"], key


if __name__ == "__main__":
    compare(CONTROL)
    if (HERE / "adjacent").exists():
        compare(HERE / "adjacent")
    for trial in HERE.glob("*/builds.json"):
        check_builds(trial.parent)
    assert read(HERE / "extensions.json") == read(HERE.parent / "agave-4.5-2026-12-14/extensions.json")
    check_replays()
    print("Verified the release grid, variants, peer rebuilds and compiled replays.")
