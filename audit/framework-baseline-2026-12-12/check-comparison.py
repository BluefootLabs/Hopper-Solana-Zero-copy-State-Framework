"""Check the Dec 12 control and retained receipts with Python 3.10+."""
from pathlib import Path
import hashlib
import json


HERE = Path(__file__).resolve().parent


def read(name):
    return json.loads((HERE / name).read_bytes())


def digest(name):
    return hashlib.sha256((HERE / name).read_bytes()).hexdigest()


def comparison(prefix):
    report = read(prefix + "results.json")
    flows = read(prefix + "flows.json")
    builds = read(prefix + "builds.json")
    assert report["build_mode"] == "rebuilt"
    assert report["peer_grid"]["flows_sha256"] == digest(prefix + "flows.json")
    index = {(r["case"], r["framework"]): r for r in flows}
    assert len(index) == len(builds) == len(flows) == 28
    assert {(r["case"], r["framework"]) for r in builds} == index.keys()
    for build in builds:
        row = index[build["case"], build["framework"]]
        assert build["ok"] and row["bytes"] == build["bytes"]
        assert row["sha256"] == build["sha256"]
        assert row["instructions"] and all(step["ok"] for step in row["instructions"])
    variants = {(group, row["label"]): row for group in ("counter", "hello")
                for row in report[group] if row["source"].startswith("measured here")}
    assert len(variants) == 14
    return report, index, variants


def verify(control, trial):
    base, old, previous = comparison(control)
    result, current, variants = comparison(trial)
    for key in ("toolchain", "release_profile", "mollusk", "lockfile_sha256", "source_commit"):
        assert base[key] == result[key], key
    assert base["peer_grid"]["fixture_commit"] == result["peer_grid"]["fixture_commit"]
    assert old.keys() == current.keys() and previous.keys() == variants.keys()
    saved = faster = count = 0
    for key, row in current.items():
        control = old[key]
        if key[1] != "hopper":
            assert row == control, key
            continue
        assert row["args"] == control["args"] and row["layouts"] == control["layouts"]
        assert row["bytes"] <= control["bytes"], key
        saved += control["bytes"] - row["bytes"]
        for before, after in zip(control["instructions"], row["instructions"], strict=True):
            assert before["name"] == after["name"]
            difference = before["compute_units"] - after["compute_units"]
            assert difference >= 0, (key, after)
            count += 1
            faster += difference > 0
    assert count == 17
    for key, after in variants.items():
        before = previous[key]
        for field in ("bytes", "initialize", "increment", "hello"):
            if field in before:
                assert after[field] <= before[field], (key, field, before[field], after[field])
        for field in before.keys() - {"bytes", "initialize", "increment", "hello", "elf_sha256"}:
            assert after[field] == before[field], (key, field)
    matrix = read(trial + "program-sizes.json")
    assert len(matrix) == len({r["package"] for r in matrix}) == 87
    for row in matrix:
        assert row["candidateBytes"] <= row["controlBytes"], row["package"]
    parity = read("parity.json")
    [counter] = [r for r in matrix if r["package"] == "hopper-counter"]
    assert counter["candidateSha256"] == parity["runs"]["narrow"]["sha256"]
    if trial:
        first = {r["package"]: r for r in read("program-sizes.json")}
        for row in matrix:
            prior = first[row["package"]]
            assert row["controlSha256"] == prior["candidateSha256"]
            assert row["controlBytes"] == prior["candidateBytes"]
        assert counter["controlSha256"] == parity["runs"]["narrow"]["sha256"]
    else:
        assert counter["controlSha256"] == parity["controlSha256"]
    cases = parity["runs"]["narrow"]["cases"]
    assert len(cases) == len({row["case"] for row in cases}) == 15
    assert all(row["candidateCu"] <= row["controlCu"] for row in cases)
    print(f"{faster}/{count} faster, {saved} bytes saved across four programs")
    print(sum(r["controlBytes"] > r["candidateBytes"] for r in matrix), "smaller in inventory")


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Enable Python assertions to check evidence")
    verify("control-", "")
    verify("", "paired-guard/")
