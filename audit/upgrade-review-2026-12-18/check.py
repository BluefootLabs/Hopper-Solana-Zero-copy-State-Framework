"""Verify the recorded inputs and optionally check a fresh comparison and managed replay."""
import argparse
import hashlib
import json
import runpy
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
GRID = HERE.parent / "revision-clients-2026-12-17"
SHARED = HERE.parent / "revision-snapshots-2026-12-17"


def read(path):
    return json.loads(path.read_text(encoding="utf8"))


def digest(path, normalize=False):
    data = path.read_bytes()
    if normalize:
        data = data.replace(b"\r\n", b"\n")
    return hashlib.sha256(data).hexdigest()


def compare(folder):
    expected = read(GRID / "results.json")
    actual = read(folder / "results.json")
    lock = digest(ROOT / "Cargo.lock")
    assert actual["lockfile_sha256"] == lock
    previous_lock = expected["lockfile_sha256"]
    for field in ("generated", "source_commit", "source_tree_clean", "lockfile_sha256"):
        expected[field] = actual[field]
    assert expected == actual, "baseline changed"
    assert digest(folder / "flows.json") == actual["peer_grid"]["flows_sha256"]
    assert read(folder / "flows.json") == read(GRID / "flows.json")
    builds = read(GRID / "builds.json")
    assert len(builds) == 28
    for row in builds:
        if row["framework"] == "hopper":
            assert row["lockSha256"] == previous_lock
            row["lockSha256"] = lock
        images = folder / "grid" / row["case"] / row["framework"]
        assert any(digest(image) == row["sha256"] for image in images.glob("*.so")), images
    assert builds == read(folder / "builds.json")
    for case in ("counter", "hello"):
        for row in actual[case]:
            assert any(digest(p) == row["elf_sha256"] for p in (folder / "sbf").rglob(row["so"])), row["so"]
    print("28 builds and flows, hello and counter variants match the pinned comparison")


def check_ports():
    flows = read(GRID / "flows.json")
    ports = read(HERE / "ports.json")
    builds = read(HERE / "programs.json")
    checks = read(HERE / "compilation.json")
    assert len(checks) == 48
    assert sum(k.startswith("init-") for k in checks) == 5
    for name, row in checks.items():
        assert row["translate"] == 0 and row["compilerInvoked"], name
        assert row["compiled"] == (row["check"] == 0), name
        if name == "local-relay":
            assert row["check"] == 101
            assert any("hopper port: grow" in e and "assign" in e for e in row["errors"])
            assert any("E0133" in e for e in row["errors"])
            assert len(row["errors"]) == 3
        else:
            assert row["check"] == 0 and not row["errors"], name
        assert row["outputs"]["src/lib.rs"]
    assert len(builds) == 9 and all(row["bytes"] > 0 for row in builds.values())
    assert {r["case"] for r in ports} == {"counter", "hello", "vault", "treasury"}
    wins = sizes = total = 0
    for row in ports:
        name = row["case"] + "-pinocchio"
        before, after = row["original"], row["sourcePort"]
        assert before in flows and before["case"] == row["case"] and before["framework"] == "pinocchio"
        assert before["layouts"] == after["layouts"]
        assert after["sha256"] == builds[name]["sha256"]
        assert after["bytes"] == builds[name]["bytes"]
        sizes += after["bytes"] <= before["bytes"]
        for a, b in zip(before["instructions"], after["instructions"], strict=True):
            assert a["name"] == b["name"] and a["ok"] and b["ok"]
            wins += b["compute_units"] <= a["compute_units"]
            total += 1
    assert (wins, total, sizes) == (9, 17, 2)
    refusals = read(HERE / "refusals.json")
    assert len({row["input"] for row in refusals}) == len(refusals) == 13
    assert all(row["error"] and row["portCU"] < row["pinocchioCU"] for row in refusals)
    print(f"Source ports versus their own originals: {wins}/{total} CU and {sizes}/4 ELF sizes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--grid", type=Path, action="append", default=[])
    parser.add_argument("--managed", type=Path, help="directory with the managed replay")
    parser.add_argument("--peer-checkout", type=Path,
                        help="build a new --managed directory using the last --grid")
    parser.add_argument("--sources", action="store_true")
    args = parser.parse_args()
    pins = read(HERE / "verification.json")
    for file, expected in pins["artifactsLF"].items():
        assert digest(HERE / file, True) == expected, file
    if args.sources:
        sources = {**pins["sourceSha256LF"], **pins["afterGridSha256LF"]}
        sources.update(pins["checkoutSha256LF"])
        for file, expected in sources.items():
            assert digest(ROOT / file, True) == expected, file
    assert len(pins["gridRuns"]) == pins["tests"]["comparison"]["matches"]
    assert len({row["generated"] for row in pins["gridRuns"]}) == len(pins["gridRuns"])
    assert pins["tests"]["workspace"]["failed"] == 0
    assert len(pins["tests"]["runtimeKani"]) == len(set(pins["tests"]["runtimeKani"])) == 23
    native = pins["tests"]["nativeKani"]
    assert not native["complete"]
    assert len(set(native["oneCanonicalAccount"])) == 23
    assert set(native["resumed"]) <= set(native["oneCanonicalAccount"])
    check_ports()
    for folder in args.grid:
        compare(folder)
    if args.peer_checkout and not (args.managed and args.grid):
        parser.error("--peer-checkout requires --managed and --grid")
    if args.managed:
        checks = runpy.run_path(str(SHARED / "check.py"))
        if args.peer_checkout:
            if args.managed.exists():
                parser.error("choose a fresh --managed output directory")
            folder = args.managed.resolve()
            checks["checks"]["replay"](folder, args.peer_checkout.resolve(), args.grid[-1].resolve())
            checks["replay_pinned_grant"](folder)
        checks["receipts"]()
        checks["lifecycle"](args.managed)
        print("Managed programs, migrations, diagnostics and state transitions match")


if __name__ == "__main__":
    main()
