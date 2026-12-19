"""Verify the client oracle, comparison runs and the shared counter replay."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OLD = HERE.parent / "revision-clients-2026-12-17"
checks = runpy.run_path(str(OLD / "check.py"))


def load(path):
    return json.loads(path.read_text(encoding="utf8"))


def digest(path):
    return hashlib.sha256(path.read_bytes().replace(b"\r\n", b"\n")).hexdigest()


def compare(grid):
    checks["compare_grid"](grid, binaries=True)
    for name in ("flows.json", "builds.json"):
        assert load(grid / name) == load(OLD / name), name
    before = load(OLD / "results.json")
    after = load(grid / "results.json")
    for field in ("generated", "source_commit", "source_tree_clean"):
        before[field] = after[field]
    assert before == after


def grant_receipt():
    original = checks["grant"]["check_grant"]()
    broken = load(HERE / "grant-header11-before.json")
    current = load(HERE / "grant.json")
    assert broken["vm"] == original["vm"] and broken["ids"][0] == original["ids"][0]
    assert all(a != b for a, b in zip(broken["ids"][1:], original["ids"][1:], strict=True))
    assert broken["bytes"] == original["bytes"] + 16
    assert current["sha256"] != original["sha256"]
    assert {**current, "sha256": original["sha256"]} == original
    return original, broken, current


def check_grant_elf(folder):
    """Undo only the two standalone layout anchors."""
    original, broken, current = grant_receipt()
    assert load(folder / "grant-pinned.json") == broken
    assert checks["sha"](folder / "grant-pinned/vault_hopper.so") == broken["sha256"]
    elf = folder / "grant/vault_hopper.so"
    buf = bytearray(elf.read_bytes())
    assert load(folder / "grant.json") == current
    assert len(buf) == current["bytes"] and checks["sha"](elf) == current["sha256"]
    for at, index in ((248, 2), (256, 1)):
        assert buf[at:at + 8].hex() == broken["ids"][index]
        buf[at:at + 8] = bytes.fromhex(original["ids"][index])

    assert hashlib.sha256(buf).hexdigest() == original["sha256"]


def replay_pinned_grant(folder):
    previous = Path.cwd()
    try:
        os.chdir(folder / "sources")
        checks["grant"]["exercise"](folder, pin_header11=True)
    finally:
        os.chdir(previous)


def lifecycle(folder):
    for name in ("report.json", "shared.json"):
        assert load(folder / name) == load(HERE / name), name
    for name in ("diagnostics.json", "curve.json"):
        assert load(folder / name) == load(checks["ORIGIN"] / name), name
    check_grant_elf(folder)
    for label in ("revision", "conflict"):
        assert checks["sha"](folder / label / "counter_hopper.so") == load(HERE / "shared.json")[label]["sha256"]
    for label in ("manual", "automatic"):
        elf = folder / label / "counter_hopper.so"
        assert checks["sha"](elf) == load(HERE / "verification.json")["manifestElf"]["sha256"]
    manual = load(folder / "manual/manifest.json")
    automatic = load(folder / "automatic/manifest.json")
    row, = automatic.pop("sharedRevisions")
    assert row == load(HERE / "contract.json")
    for ix in automatic["instructions"]:
        account, = [a for a in ix["accounts"] if a["name"] == "record"]
        assert account.pop("address") == load(HERE / "shared.json")["vm"]["record"]
        assert account["writable"] == (ix["name"] == "register") and not account["signer"]
    assert automatic == manual


def receipts():
    grant_receipt()
    before = load(OLD / "shared.json")
    after = load(HERE / "shared.json")
    assert load(OLD / "report.json") == load(HERE / "report.json")
    assert before["original"] == after["original"]
    for label in ("revision", "conflict"):
        assert before[label]["ids"] == after[label]["ids"]
        assert after[label]["bytes"] <= before[label]["bytes"]
    for field in ("incrementCu", "readCu", "upgradeCu"):
        assert after["vm"][field] < before["vm"][field]
        before["vm"][field] = after["vm"][field]
    assert before["vm"] == after["vm"]
    row = load(HERE / "contract.json")
    assert [bytes(row[k]).hex() for k in ("seed", "id", "record")] == after["revision"]["ids"]
    assert row["length"] == after["vm"]["instanceBytes"]
    assert row["bodySize"] == 8 and row["version"] == 2 and row["mask"] == 129
    trials = load(HERE / "trials.json")
    selected = trials["signer-seed"]
    assert selected["bytes"] == after["revision"]["bytes"]
    assert selected["sha256"] == after["revision"]["sha256"]
    assert len(trials) == 49
    for trial in trials.values():
        for key in ("refusals", "writerConflicts", "incrementV1Cu", "initV1Cu"):
            assert trial[key] == after["vm"][key], key
    for field in ("incrementCu", "readCu", "upgradeCu", "registerCu", "prefundedCu"):
        assert selected[field] == after["vm"][field]
    assert len({v["case"] for v in load(HERE / "vectors.json")}) == 29


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", action="store_true")
    parser.add_argument("--grid", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--peer-checkout", type=Path)
    args = parser.parse_args()
    pins = load(HERE / "verification.json")
    for file, sha in pins["artifactsLF"].items():
        assert digest(HERE / file) == sha, file
    if args.source:
        for file, sha in pins["sourceSha256LF"].items():
            assert digest(ROOT / file) == sha, file
    receipts()
    if args.grid:
        compare(args.grid.resolve())
    if args.peer_checkout:
        if not args.grid or not args.out or args.out.exists():
            parser.error("rebuild requires --grid and a fresh --out")
        checks["replay"](args.out.resolve(), args.peer_checkout.resolve(), args.grid.resolve())
        replay_pinned_grant(args.out.resolve())
    if args.out:
        lifecycle(args.out.resolve())
    print("Shared revision receipts verified.")
