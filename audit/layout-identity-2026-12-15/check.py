"""Check the compiled layout probes and re-measurement against the nine-byte control."""
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "seeded-tag-2026-12-15"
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


def counter_id(field):
    wire = f"hopper:wire:v2|S:Counter|V:1|f0:bump:u8|f1:{field}:WireU64"
    body = hashlib.sha256(wire.encode()).digest()[:8]
    return hashlib.sha256(b"hopper:tag9:" + body).digest()[:8]


def same_address():
    rows = read(HERE / "same-pda.json")
    assert len(rows) == 24
    assert len({(r["programId"], r["key"], r["tag"], r["bump"]) for r in rows}) == 1
    assert rows[0]["tag"] == 0x49
    ids = {bytes(r["expectedId"]) for r in rows}
    assert ids == {counter_id("count"), counter_id("ticks")}
    proof = read(HERE / "verification.json")["samePda"]
    assert proof["currentElfSha256"] == read(HERE / "results.json")["counter"][1]["elf_sha256"]
    assert proof["alternatePatchSha256"] == hashlib.sha256(
        (HERE / "alternate.patch").read_text(encoding="utf-8").encode()
    ).hexdigest()
    a, b = (int.from_bytes(i, "little") for i in ids)
    alias = a ^ b
    values = {0, 1, 1 << 63, (1 << 64) - 2, (1 << 64) - 1, alias}
    # Two legal payloads have the same encoding under a layout-XOR overlay.
    assert a ^ 0 == b ^ alias and alias != 0
    expected = {(dst, src, v) for dst in ids for src in ids for v in values}
    for row in rows:
        dst, src = bytes(row["expectedId"]), bytes(row["actualId"])
        value = int(row["value"])
        expected.remove((dst, src, value))
        assert row["own"] == (dst == src)
        if dst != src:
            assert row["result"] == "Err(InvalidAccountData)"
        elif value == (1 << 64) - 1:
            assert row["result"] == "Err(ArithmeticOverflow)"
        else:
            assert row["result"] == "Ok(())"
    assert not expected


def changes(folder):
    control = read(BASE / "replays.json")
    replays = read(folder / "replays.json")
    assert set(replays) == {"table", "walk"}
    counts = []
    for key, rows in replays.items():
        baseline = {r["case"]: r for r in control[key]}
        assert len(rows) == len(baseline) == 60
        slower = 0
        for row in rows:
            prior = baseline.pop(row["case"])
            assert row["result"] == prior["result"]
            assert row["priorCu"] == prior["candidateCu"]
            slower += row["candidateCu"] > prior["candidateCu"]
        assert not baseline
        counts.append(slower)
    return counts


def compare():
    reference, original = capture(BASE)
    trials = ["two-digests", "static-pair", "split-pair", "shared-code", "cold-neg", "page-offset"]
    for trial in [*trials, "."]:
        directory = HERE / trial
        report, rows = capture(directory)
        for key in ("toolchain", "mollusk", "agave", "lockfile_sha256", "release_profile"):
            assert reference[key] == report[key]
        assert reference["peer_grid"]["fixture_commit"] == report["peer_grid"]["fixture_commit"]
        assert [r for r in rows if r["framework"] != "hopper"] == [
            r for r in original if r["framework"] != "hopper"
        ]
        extra = changes(directory)
        if trial in trials[:3]:
            assert [r for r in rows if r["case"] != "counter"] == [
                r for r in original if r["case"] != "counter"
            ]
            assert report["counter"][1]["account_size"] == 17
            assert report["counter"][1]["minimum_lamports"] == 373375
            assert all(extra)
        if trial in ("page-offset", "."):
            assert not any(extra)
            assert not OBSERVER["compare"](original, rows)
            assert not DRIVER["ratchet"](report, reference)
            for old, new in zip(original, rows, strict=True):
                assert old["instructions"] == new["instructions"]
                assert old["layouts"] == new["layouts"]
                delta = 8 if new["framework"] == "hopper" and new["case"] != "hello" else 0
                assert old["bytes"] - new["bytes"] == delta
            gates = read(directory / "gates.json")
            assert gates["control"] == read(BASE / "gates.json")["retained"]
            assert gates["retained"]["cases"] == gates["control"]["cases"]
            assert len(gates["retained"]["cases"]) == 37
            for program, elf in gates["retained"]["programs"].items():
                assert elf["bytes"] <= gates["control"]["programs"][program]["bytes"]
        c = report["counter"][1]
        print(trial, c["bytes"], c["initialize"], c["increment"], c["account_size"], extra)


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
    same_address()
    compare()
    scorecard()
    for filename in ("builds.json", "flows.json", "gates.json", "replays.json"):
        assert read(HERE / filename) == read(HERE / "page-offset" / filename)
    for key in ("counter", "hello"):
        assert read(HERE / "results.json")[key] == read(HERE / "page-offset/results.json")[key]
    assert read(HERE / "extensions.json") == read(BASE / "extensions.json")
    for group, cases in read(HERE / "other-calls.json").items():
        prior = read(BASE / "other-calls.json")[group]
        assert len(cases) == len(prior) == 32
        for row, old in zip(cases, prior, strict=True):
            assert row["candidateCu"] == row["controlCu"] == old["candidateCu"]
            for key in row.keys() - {"controlCu"}:
                assert row[key] == old[key]
