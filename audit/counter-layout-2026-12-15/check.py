"""Compare both two-account readers with the preceding layout."""
import hashlib
import json
import runpy
from pathlib import Path

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "counter-size-2026-12-15"
DRIVER = runpy.run_path(str(HERE.parents[1] / "scripts/bench-framework-comparison.py"))
OBSERVER = runpy.run_path(str(HERE.parent / "framework-baseline-2026-12-11/measure.py"))


def read(path):
    return json.loads(path.read_bytes())


def grid(folder):
    capture = read(folder / "results.json")
    path = folder / "flows.json"
    assert hashlib.sha256(path.read_bytes()).hexdigest() == capture["peer_grid"]["flows_sha256"]
    rows = read(path)
    DRIVER["check_observations"](read(folder / "builds.json"), rows, capture)
    return {(r["case"], r["framework"]): r for r in rows}


def compare():
    old, new = grid(BASE), grid(HERE)
    assert old.keys() == new.keys()
    for key, row in new.items():
        prior = old[key]
        if key != ("counter", "hopper"):
            assert row == prior, key
            continue
        # The wire change moves the bump and count back one byte.
        assert prior["args"] == OBSERVER["arguments"](*key, 11)
        assert row["args"] == OBSERVER["arguments"](*key, 10)
        prior["args"] = row["args"]
        assert prior["layouts"]["counter"]["bytes"] == 20
        assert row["layouts"]["counter"]["bytes"] == 19
    assert not OBSERVER["compare"](list(old.values()), list(new.values()))
    assert not DRIVER["ratchet"](read(HERE / "results.json"), read(BASE / "results.json"))
    assert read(HERE / "extensions.json") == read(BASE / "extensions.json")
    for path in HERE.glob("*/builds.json"):
        grid(path.parent)


def compare_calls():
    for mode, calls in read(HERE / "replays.json").items():
        assert len({r["case"] for r in calls}) == len(calls) == 60
        for row in calls:
            assert row["result"] == row["previousResult"], row
            assert row["candidateCu"] <= row["previousCu"], row
            assert row["candidateCu"] <= row["controlCu"], row
        print(mode, sum(r["candidateCu"] < r["previousCu"] for r in calls), "cheaper of", len(calls))
    gates = read(HERE / "gates.json")
    assert len(gates["control"]["cases"]) == 37
    assert gates["control"]["cases"] == gates["retained"]["cases"]
    for name, old in gates["control"]["programs"].items():
        assert gates["retained"]["programs"][name]["bytes"] == old["bytes"]
    assert read(HERE / "other-calls.json") == {
        name: calls for name, calls in read(BASE / "replays.json").items() if name != "counter"
    }


if __name__ == "__main__":
    compare()
    compare_calls()
    print("Verified the peer grid, both reader paths, other compiled calls and gate programs.")
