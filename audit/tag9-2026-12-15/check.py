"""Verify the 18-byte counter and the strict replay against the 19-byte control."""
import hashlib
import json
import runpy
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
BASE = HERE.parent / "counter-layout-2026-12-15"
DRIVER = runpy.run_path(str(ROOT / "scripts/bench-framework-comparison.py"))
OBSERVER = runpy.run_path(str(HERE.parent / "framework-baseline-2026-12-11/measure.py"))


def read(path):
    return json.loads(path.read_bytes())


def capture(folder):
    report = read(folder / "results.json")
    path = folder / "flows.json"
    assert hashlib.sha256(path.read_bytes()).hexdigest() == report["peer_grid"]["flows_sha256"]
    rows = read(path)
    DRIVER["check_observations"](read(folder / "builds.json"), rows, report)
    return {(r["case"], r["framework"]): r for r in rows}


def compare():
    old, layout, new = map(capture, (BASE, HERE / "layout", HERE))
    assert old.keys() == layout.keys() == new.keys()
    assert read(BASE / "extensions.json") == read(HERE / "extensions.json")
    for path in HERE.glob("*/builds.json"):
        capture(path.parent)
    for key, row in new.items():
        before = old[key]
        if key[1] != "hopper" or key[0] == "hello":
            assert before == row, key
        else:
            assert row["bytes"] == before["bytes"] - 8
        if key == ("counter", "hopper"):
            assert before["args"] == OBSERVER["arguments"](*key, 10)
            assert row["args"] == OBSERVER["arguments"](*key, 9)
            assert before["layouts"]["counter"]["bytes"] == 19
            assert row["layouts"]["counter"] == {"bytes": 18, "minimumLamports": 375950}
            before["args"] = row["args"]
        else:
            assert layout[key] == before, key
        assert before["instructions"] == row["instructions"]
    assert not OBSERVER["compare"](list(old.values()), list(new.values()))
    assert not DRIVER["ratchet"](read(HERE / "results.json"), read(BASE / "results.json"))
    assert capture(HERE / "custom") == new
    for name in ("hello", "counter"):
        assert read(HERE / "custom/results.json")[name] == read(HERE / "results.json")[name]


def replays():
    previous = read(BASE / "replays.json")
    cases = read(HERE / "replays.json")
    assert set(cases) == {"table", "walk"}
    for mode, rows in cases.items():
        control = {r["case"]: r for r in previous[mode]}
        assert len(rows) == len(control) == 60
        for row in rows:
            name = "byte 1" if row["case"] == "version" else row["case"]
            prior = control.pop(name)
            assert row["result"] == row["previousResult"] == prior["result"]
            assert row["candidateCu"] == row["controlCu"] == row["previousCu"] == prior["candidateCu"]
    assert read(HERE / "other-calls.json") == read(BASE / "other-calls.json")
    gates = read(HERE / "gates.json")
    assert gates["control"] == read(BASE / "gates.json")["retained"]
    assert len(gates["control"]["cases"]) == 37
    assert gates["retained"]["cases"] == gates["control"]["cases"]
    for name, old in gates["control"]["programs"].items():
        assert gates["retained"]["programs"][name]["bytes"] <= old["bytes"]
    rejected = read(HERE / "shared-base/gates.json")
    changes = {k: v - rejected["control"]["cases"][k]
               for k, v in rejected["retained"]["cases"].items()
               if v != rejected["control"]["cases"][k]}
    assert changes == {"00 open under a sealed gate": 2, "03 post under a sealed gate": 2}


if __name__ == "__main__":
    compare()
    replays()
    print("Verified the full grid, two builds, refusal costs and independent gates.")
