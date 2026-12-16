"""Check the packed membership and permission measurements."""
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "vault-dispatch-2026-12-15"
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


def grid():
    control, before = capture(BASE)
    for folder in (HERE / "high-bit", HERE / "nonempty", HERE):
        report, rows = capture(folder)
        for key in ("toolchain", "agave", "mollusk", "release_profile", "lockfile_sha256"):
            assert report[key] == control[key]
        assert report["peer_grid"]["fixture_commit"] == control["peer_grid"]["fixture_commit"]
        assert not DRIVER["ratchet"](report, control)
        assert len(rows) == len(before) == 28
        for old, new in zip(before, rows, strict=True):
            if (old["case"], old["framework"]) != ("treasury", "hopper"):
                assert old == new
                continue
            assert old["layouts"]["member"] == {"bytes": 92, "minimumLamports": 566500}
            assert new["layouts"] == {**old["layouts"], "member": {"bytes": 91, "minimumLamports": 563925}}
        deltas = OBSERVER["compare"](before, rows)
        if folder.name == "high-bit":
            assert len(deltas) == 2
        else:
            assert not deltas
        print(folder.name, "regressions", deltas)
    for filename in ("flows.json", "builds.json"):
        assert read(HERE / filename) == read(HERE / "nonempty" / filename)
    for key in ("hello", "counter"):
        assert read(HERE / "results.json")[key] == read(HERE / "nonempty/results.json")[key]
    assert read(HERE / "extensions.json") == read(BASE / "extensions.json")


def calls():
    replays = read(HERE / "replays.json")
    assert {k: len(v) for k, v in replays.items()} == {
        "table": 60, "walk": 60, "vault": 32, "storedAuthority": 32, "exits": 29
    }
    for group, rows in replays.items():
        if group == "exits":
            prior = read(BASE / "exits.json")
        elif group in ("vault", "storedAuthority"):
            prior = read(BASE / "other-calls.json")[group]
        else:
            prior = read(BASE / "replays.json")[group]
        for new, old in zip(rows, prior, strict=True):
            assert new["candidateCu"] == new["controlCu"] == old["candidateCu"]
            assert all(new[key] == old[key] for key in new.keys() - {"controlCu"})
    gates = read(HERE / "gates.json")
    assert gates["retained"] == gates["control"] == read(BASE / "gates.json")["retained"]
    assert len(gates["control"]["cases"]) == 37
    checked = read(HERE / "permissions.json")
    expected = {("role", r, 1) for r in (0, 1, 2, 3, 4, 128, 255)}
    expected.update((name, role, active) for name in ("update", "create", "approve", "execute")
                    for role in (1, 2, 3) for active in (0, 1, 255))
    assert len(checked) == len(expected) == 43
    assert {(r["call"], r["role"], r["active"]) for r in checked} == expected
    assert all(r["candidateCu"] <= r["controlCu"] for r in checked)
    trial = read(HERE / "nonempty/permissions.json")
    assert [r for r in checked if r["call"] != "create"] == trial
    rejected = read(HERE / "high-bit/permissions.json")
    assert len(rejected) == len(trial) == 34
    for old, new in zip(rejected, trial, strict=True):
        assert all(old[k] == new[k] for k in old.keys() - {"candidateCu"})
    for r in checked:
        kind, flags = r["call"], r["role"]
        if kind in ("approve", "execute", "create"):
            mask = {"approve": 1, "execute": 2, "create": 0}[kind]
            allowed = r["active"] != 0 and flags & mask == mask
            expected = "Ok(())" if allowed else "Err(IncorrectAuthority)"
        else:
            expected = "Ok(())" if 1 <= flags <= 3 else "Err(InvalidArgument)"
        assert r["result"] == expected


def packed_peer():
    row = read(HERE / "pinocchio-permissions.json")
    original = next(r for r in read(BASE / "extensions.json")
                    if r["case"] == "treasury" and r["peer"] == "pinocchio-r2")
    for key in ("commit", "lockSha256", "args", "case", "peer"):
        assert row[key] == original[key]
    assert row["layouts"] == {**original["layouts"], "member": {"bytes": 83, "minimumLamports": 543325}}
    assert row["bytes"] <= original["bytes"]
    for a, b in zip(row["instructions"], original["instructions"], strict=True):
        assert a["ok"] and a["name"] == b["name"] and a["compute_units"] <= b["compute_units"]
    return row


def scorecard():
    lines = (HERE / "scorecard.md").read_text(encoding="utf-8").splitlines()
    old = (BASE / "scorecard.md").read_text(encoding="utf-8").splitlines()
    def peers(text):
        return [r for r in text if r.startswith("|") and not r.startswith(("| Hopper |", "| Pinocchio r2 packed |"))]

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


    row = packed_peer()
    costs = [f"{i['compute_units']:,}" for i in row["instructions"]]
    expected = [[f"{row['bytes']:,}", *costs[:5]], [f"{row['bytes']:,}", *costs[5:]],
                [f"{a['bytes']} / {a['minimumLamports']:,}" for a in row["layouts"].values()]]
    assert expected == [r.strip("| ").split(" | ")[1:] for r in lines if r.startswith("| Pinocchio r2 packed |")]


if __name__ == "__main__":
    grid()
    calls()
    scorecard()
