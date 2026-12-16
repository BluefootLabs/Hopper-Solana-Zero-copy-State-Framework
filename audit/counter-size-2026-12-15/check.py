"""Verify the counter trend, full peer grid and differential executions."""
import hashlib
import json
import runpy
from pathlib import Path

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "binary-size-2026-12-15"
DRIVER = runpy.run_path(str(HERE.parents[1] / "scripts/bench-framework-comparison.py"))


def read(path):
    return json.loads(path.read_bytes())


def grid(folder):
    desc = read(folder / "results.json")
    flows = folder / "flows.json"
    assert hashlib.sha256(flows.read_bytes()).hexdigest() == desc["peer_grid"]["flows_sha256"]
    DRIVER["check_observations"](read(folder / "builds.json"), read(flows), desc)
    return {(r["case"], r["framework"]): r for r in read(flows)}


def compare():
    old = grid(BASE)
    current = grid(HERE)
    assert old.keys() == current.keys()
    assert read(HERE / "extensions.json") == read(BASE / "extensions.json")
    for key, row in current.items():
        control = old[key]
        if key[1] != "hopper":
            assert row == control, key
            continue
        assert row["bytes"] <= control["bytes"], key
        assert row["layouts"] == control["layouts"], key
        for x, y in zip(row["instructions"], control["instructions"], strict=True):
            assert x["name"] == y["name"] and x["ok"] and y["ok"]
            assert x["compute_units"] == y["compute_units"], key
    issues = DRIVER["ratchet"](read(HERE / "results.json"), read(BASE / "results.json"))
    assert not issues, issues
    for variant in HERE.glob("*/builds.json"):
        grid(variant.parent)


def check_replays():
    old, new = read(HERE / "controls.json"), read(HERE / "replays.json")
    for name, size in [("counter", 38), ("vault", 32), ("storedAuthority", 32)]:
        assert len(old[name]) == size
        for control, result in zip(old[name], new[name], strict=True):
            assert result["candidateCu"] <= result["controlCu"]
            assert dict(result, candidateCu=result["controlCu"]) == control
    gates = read(HERE / "gates.json")
    assert len(gates["control"]["cases"]) == 37
    assert gates["control"] == gates["retained"]


if __name__ == "__main__":
    compare()
    check_replays()
    runpy.run_path(str(HERE / "history.py"))["render"]()
    print("Verified the counter histories, comparison, 102 replays and 37 gate calls.")
