"""Check both seeded builds and the archived 10-byte-header control."""
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "tag9-2026-12-15"
DRIVER = runpy.run_path(str(HERE.parents[1] / "scripts/bench-framework-comparison.py"))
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


def comparison():
    old, first, new = map(capture, (BASE, HERE / "first", HERE))
    assert first == new and old.keys() == new.keys()
    assert read(HERE / "builds.json") == read(HERE / "first/builds.json")
    assert read(HERE / "extensions.json") == read(BASE / "extensions.json")
    assert not OBSERVER["compare"](list(old.values()), list(new.values()))
    report = read(HERE / "results.json")
    before = read(BASE / "results.json")
    for k in ("hello", "counter", "release_profile", "toolchain", "mollusk", "agave", "lockfile_sha256"):
        assert report[k] == read(HERE / "first/results.json")[k]
    assert not DRIVER["ratchet"](report, before)
    seeded = [r for r in report["counter"] if "stored seeds" in r["label"]]
    assert len(seeded) == 3
    for row in seeded:
        prior = next(r for r in before["counter"] if r["label"] == row["label"])
        assert row["initialize"] == prior["initialize"]
        assert (row["account_size"], row["minimum_lamports"]) == (50, 458350)
        assert row["increment"] == prior["increment"] - 1
        assert row["bytes"] == prior["bytes"] - 8

    changed = set()
    cheaper = 0
    for key, row in new.items():
        case, peer = key
        prior = old[key]
        if peer != "hopper" or case in ("hello", "counter"):
            assert prior == row, key
            continue
        assert prior["args"] == row["args"]
        assert prior["bytes"] - row["bytes"] == {"vault": 24, "treasury": 248}[case]
        for name, layout in row["layouts"].items():
            previous = prior["layouts"][name]
            assert layout["bytes"] == previous["bytes"] - 1
            assert layout["minimumLamports"] == previous["minimumLamports"] - 2575
            changed.add(name)
        for a, b in zip(prior["instructions"], row["instructions"], strict=True):
            assert a["name"] == b["name"] and a["ok"] and b["ok"]
            assert b["compute_units"] <= a["compute_units"]
            cheaper += b["compute_units"] < a["compute_units"]
    assert changed == {"vault", "treasury", "member", "proposal"} and cheaper == 12


def balance_case(case, size):
    # Match the three prefunding boundaries relative to each layout's rent.
    prefix, amount = case.split("balance ")
    if amount.isdigit():
        rate = int(prefix.split(",")[0].split()[1])
        offset = int(amount) - (size + 128) * rate
        if offset in (-1, 0, 1):
            return prefix + f"rent {offset:+d}"
    return case


def replays():
    previous = read(BASE / "replays.json")
    rows = read(HERE / "replays.json")
    assert rows.keys() == previous.keys() == {"table", "walk"}
    for mode, cases in rows.items():
        prior = {r["case"]: r for r in previous[mode]}
        assert len(cases) == len(prior) == 60
        for case in cases:
            control = prior.pop(case["case"])
            assert case["result"] == case["previousResult"] == control["result"]
            assert case["candidateCu"] == case["controlCu"] == case["previousCu"] == control["candidateCu"]
    previous = read(BASE / "other-calls.json")
    rows = read(HERE / "other-calls.json")
    assert rows.keys() == previous.keys() == {"vault", "storedAuthority"}
    for group, cases in rows.items():
        assert len(cases) == len(previous[group]) == 32
        for case, control in zip(cases, previous[group], strict=True):
            if group == "vault":
                for flag in ("occupied", "payerSigner", "payerWritable", "vaultSigner", "vaultWritable"):
                    assert case[flag] == control[flag]
            else:
                assert balance_case(case["case"], 50) == balance_case(control["case"], 51)
            assert case["result"] == control["result"]
            assert case["candidateCu"] == case["controlCu"] <= case["previousCu"] == control["candidateCu"]
    gates = read(HERE / "gates.json")
    assert len(gates["retained"]["cases"]) == 37
    assert gates["retained"] == gates["control"] == read(BASE / "gates.json")["retained"]


if __name__ == "__main__":
    comparison()
    replays()
    print("Verified the grid, two builds, four smaller accounts, 184 replays and 37 gate calls.")
