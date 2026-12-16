"""Check the four grids, both ledger placements and the proposal boundary cases."""
import hashlib
import json
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
BASE = HERE.parent / "gate-calls-2026-12-15"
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
    control, before = capture(HERE / "control")
    assert before == read(BASE / "flows.json")
    for folder in (HERE / "zero", HERE / "width", HERE):
        report, rows = capture(folder)
        for key in ("toolchain", "agave", "mollusk", "release_profile", "lockfile_sha256",
                    "source_commit", "hello", "counter", "lamports_per_byte"):
            assert report[key] == control[key], (folder, key)
        assert report["peer_grid"]["fixture_commit"] == control["peer_grid"]["fixture_commit"]
        for old, new in zip(before, rows, strict=True):
            if folder == HERE or (old["case"], old["framework"]) != ("treasury", "hopper"):
                assert new == old
            else:
                assert new["bytes"] > old["bytes"]
                assert new["layouts"]["proposal"]["bytes"] == 148
                for a, b in zip(old["instructions"], new["instructions"], strict=True):
                    assert a["name"] == b["name"]
                    if a["name"] in ("create_proposal", "approve_proposal", "execute_proposal"):
                        assert b["compute_units"] > a["compute_units"]
                    else:
                        assert a == b
        if folder == HERE:
            assert not OBSERVER["compare"](before, rows)
            assert not DRIVER["ratchet"](report, control)
    for name in ("builds.json", "extensions.json", "pinocchio-permissions.json", "deployments.json"):
        assert read(HERE / name) == read(BASE / name)
    assert len(read(HERE / "deployments.json")) == 58
    for name in ("scorecard.md", "packed.md"):
        assert (HERE / name).read_text(encoding="utf8") == (BASE / name).read_text(encoding="utf8")


def nonces():
    control = read(HERE / "control/nonces.json")
    assert read(HERE / "nonces.json") == control
    assert [r["id"] for r in control] == [
        0, 1, 2, 255, 256, 65535, 65536, 2**32 - 1, 2**32, 2**63, 2**64 - 2, 2**64 - 1]
    for folder in (HERE / "zero", HERE / "width", HERE):
        trial = read(folder / "nonces.json")
        for a, b in zip(control, trial, strict=True):
            assert a["id"] == b["id"]
            if a["id"] == 2**64 - 1:
                assert a["error"] == b["error"] == "ArithmeticOverflow"
                continue
            assert (a["address"], a["bump"]) == (b["address"], b["bump"])
            assert a["bytes"] == 156
            assert b["bytes"] == (148 if folder != HERE and b["id"] == 0 else 156)
            assert b["minimumLamports"] == (b["bytes"] + 128) * 2575
        [row] = [r for r in read(folder / "flows.json")
                 if r["framework"] == "hopper" and r["case"] == "treasury"]
        assert [trial[0][k] for k in ("create", "approve", "execute")] == [
            i["compute_units"] for i in row["instructions"][6:9]]


def ledger():
    data = read(HERE / "pages.json")
    wide, packed = data["wide"], data["packed"]
    assert len(data["sdk"]) == 22 and len(wide["pages"]) == 6
    assert len(wide["layouts"]) == 2
    for a, b, mode in zip(wide["layouts"], packed["layouts"], ("one", "four"), strict=True):
        assert (a["header"], b["header"]) == (16, 10)
        assert a["seed"] == b["seed"] == a["layout"]
        assert b["layout"] == a["seed"][6:] + [255 - x for x in a["seed"][:6]]
        assert packed["builds"][mode]["index"]["addressId"] == bytes(a["seed"]).hex()
        assert "addressId" not in wide["builds"][mode]["index"]
        assert wide["sizes"][mode] - packed["sizes"][mode] == 48
    for a, b in zip(wide["pages"], packed["pages"], strict=True):
        assert a == b | {"bytes": 144, "minimumLamports": 700400}
        assert (b["bytes"], b["minimumLamports"]) == (138, 684950)
        [sdk] = [x for x in data["sdk"] if x["lanes"] == a["lanes"] and x["id"] == str(a["id"])]
        assert sdk["key"] == a["key"]
    calls = list(zip(wide["calls"], packed["calls"], strict=True))
    assert len(calls) == 176
    for a, b in calls:
        assert a == b | {"cu": a["cu"]}
        assert b["cu"] <= a["cu"]
    accepted = [(a, b) for a, b in calls if a["result"] == "Ok(())"]
    assert len(accepted) == 18 and all(1 <= a["cu"] - b["cu"] <= 3 for a, b in accepted)
    assert sum(a["cu"] > b["cu"] for a, b in calls) == 32
    assert sum(a["result"] == "Err(InvalidAccountData)" for a, _ in calls) == 136


if __name__ == "__main__":
    grid()
    nonces()
    ledger()
    print("Verified all four grids, deployment copies, nonce histories and indexed page results")
