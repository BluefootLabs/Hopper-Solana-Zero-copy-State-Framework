"""Check the vault close, transfer and selector measurements."""
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "layout-identity-2026-12-15"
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
    return report, rows


def verify_comparisons():
    baseline, before = capture(BASE)
    trials = ("balance", "inline-pair", "bound-drain", "one-pass",
              "zero-bytes", "inline-transfer", "first-byte", ".")
    for trial in trials:
        folder = HERE / trial
        report, rows = capture(folder)
        for key in ("agave", "mollusk", "toolchain", "release_profile", "lockfile_sha256"):
            assert report[key] == baseline[key]
        assert report["peer_grid"]["fixture_commit"] == baseline["peer_grid"]["fixture_commit"]
        assert len(rows) == len(before) == 28
        for new, old in zip(rows, before, strict=True):
            if old["framework"] != "hopper":
                assert new == old
            assert new["layouts"] == old["layouts"]
        programs = {r["case"]: r for r in rows if r["framework"] == "hopper"}
        slower = OBSERVER["compare"](before, rows)
        if trial == "inline-pair":
            assert slower and programs["vault"]["bytes"] == 6104
        elif trial == "first-byte":
            assert len(slower) == 1 and report["hello"][1]["hello"] == 114
        else:
            assert not slower and not DRIVER["ratchet"](report, baseline)
        if trial != "first-byte":
            exits = read(folder / "exits.json")
            control = read(HERE / "exits.json")
            assert len(exits) == (15 if trial == "inline-pair" else 29)
            for row, old in zip(exits, control):
                for key in ("case", "controlCu", "result"):
                    assert row[key] == old[key]
            increases = [r for r in exits if r["candidateCu"] > r["controlCu"]]
            assert bool(increases) == (trial == "inline-pair")
        print(trial, programs["vault"]["bytes"], programs["treasury"]["bytes"], slower)

    first = HERE / "zero-bytes"
    for key in ("counter", "hello"):
        assert read(HERE / "results.json")[key] == read(first / "results.json")[key]
    for file in ("builds.json", "flows.json", "exits.json", "gates.json", "side.json"):
        assert read(HERE / file) == read(first / file)
    assert read(HERE / "extensions.json") == read(BASE / "extensions.json")


def verify_calls():
    old = read(BASE / "replays.json")
    for mode in ("table", "walk"):
        rows = read(HERE / "replays.json")[mode]
        assert len(rows) == 60
        for row, prior in zip(rows, old[mode], strict=True):
            assert (row["case"], row["result"]) == (prior["case"], prior["result"])
            assert row["candidateCu"] == row["controlCu"] == row["priorCu"] == prior["candidateCu"]
    for group in ("vault", "storedAuthority"):
        before = read(BASE / "other-calls.json")[group]
        after = read(HERE / "other-calls.json")[group]
        assert len(after) == 32
        for row, prior in zip(after, before, strict=True):
            assert row["controlCu"] == prior["candidateCu"] == row["candidateCu"]
            for key in prior.keys() - {"controlCu"}:
                assert row[key] == prior[key]
    gates = read(HERE / "gates.json")
    assert gates["control"] == read(BASE / "gates.json")["retained"]
    assert len(gates["control"]["cases"]) == 37
    assert gates["retained"] == gates["control"]
    other = read(HERE / "side.json")
    for name in ("holds", "canonical"):
        before, after = (other[k][name] for k in ("control", "retained"))
        assert before["passed"] == after["passed"]
        assert after["bytes"] < before["bytes"]
        assert all(b <= a for a, b in zip(before["cu"], after["cu"], strict=True))
    exits = read(HERE / "exits.json")
    assert len({r["case"] for r in exits}) == 29
    assert sum(r["controlCu"] > r["candidateCu"] for r in exits) == 5
    for row in exits:
        if row["controlCu"] != row["candidateCu"]:
            assert row["result"] == "Ok(())"
            assert (row["controlCu"], row["candidateCu"]) == (118, 107)


def verify_examples():
    examples = read(HERE / "programs.json")
    control = examples["control"]
    retained = examples["retained"]
    assert control["groupCases"] == retained["groupCases"] == 7
    assert len(retained["cu"]) == 17
    assert all(b <= a for a, b in zip(control["cu"], retained["cu"], strict=True))
    assert control["programs"].keys() == retained["programs"].keys()
    for program, artifact in retained["programs"].items():
        assert artifact["bytes"] <= control["programs"][program]["bytes"]
    multisig = "examples/hopper-bounded-multisig"
    assert examples["inline-transfer"]["programs"][multisig]["bytes"] > control["programs"][multisig]["bytes"]


def scorecard():
    lines = (HERE / "scorecard.md").read_text(encoding="utf-8").splitlines()
    old = (BASE / "scorecard.md").read_text(encoding="utf-8").splitlines()
    def peers(text):
        return [r for r in text if r.startswith("|") and not r.startswith("| Hopper |")]

    assert peers(lines) == peers(old)
    measured = []
    for r in read(HERE / "flows.json"):
        if r["framework"] != "hopper":
            continue
        calls = [f"{i['compute_units']:,}" for i in r["instructions"]]
        for start in range(0, len(calls), 5):
            measured.append([f"{r['bytes']:,}", *calls[start:start+5]])
        if r["layouts"]:
            measured.append([f"{v['bytes']} / {v['minimumLamports']:,}" for v in r["layouts"].values()])
    actual = [r.strip("| ").split(" | ")[1:] for r in lines if r.startswith("| Hopper |")]
    assert actual == measured


if __name__ == "__main__":
    verify_comparisons()
    verify_calls()
    verify_examples()
    scorecard()
