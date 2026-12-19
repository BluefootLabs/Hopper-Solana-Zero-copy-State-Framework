"""Replay shared counter revisions alongside the ordinary and managed programs."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PREVIOUS = HERE.parent / "managed-revision-2026-12-17/check.py"
prior = runpy.run_path(str(PREVIOUS))
managed = prior["managed"]
driver = prior["driver"]
read = prior["read"]


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def exercise(out, grid):
    assert Path.cwd() == (out / "sources").resolve() and Path.cwd() != ROOT
    path = managed["fixture"]("counter") / "src/lib.rs"
    test = Path("bench/framework-comparison/verifier/tests/shared_counter.rs")
    v1 = grid / "grid/counter/hopper/counter_hopper.so"
    report = {"original": {"bytes": v1.stat().st_size, "sha256": sha(v1)}}
    fixture = (HERE / "counter.rs").read_text(encoding="utf-8")
    original = path.read_bytes()
    created = False
    try:
        def build(source, label):
            path.write_text(source, encoding="utf-8")
            binary, info = managed["build"]("counter", out / label)
            with path.open("a", encoding="utf-8") as handle:
                handle.write("""
#[test]
fn ids() {
    println!("KEYS {:?} {:?} {:?}", Counter::BOUND_SEED, CURRENT.layout_id(), CURRENT.address().as_array());
}
""")
            output = driver["run"](["cargo", "test", "--locked", "--lib", "-p",
                                    "counter-hopper", "ids", "--", "--nocapture"])
            ids, = re.findall(r"KEYS (\[.*?\]) (\[.*?\]) (\[.*?\])", output)
            info["ids"] = [bytes(json.loads(x)).hex() for x in ids]
            report[label] = info
            return binary, ids

        v2, ids = build(fixture, "revision")
        other, conflicting = build(fixture.replace("remaining", "quota"), "conflict")
        assert ids[0] == conflicting[0] and ids[1] != conflicting[1] and ids[2] == conflicting[2]
        source = (HERE / "lifecycle.rs").read_text(encoding="utf-8")
        for token, value in zip(("WORD_BYTES", "TARGET_ID", "RECORD_KEY"), ids, strict=True):
            assert source.count(token) == 1
            source = source.replace(token, value)
        with test.open("x", encoding="utf-8") as handle:
            created = True
            handle.write(source)
        result = driver["run"](["cargo", "test", "--locked", "-p", "hopper-framework-verifier",
                                "--features", "header0", "--test", "shared_counter", "--", "--nocapture"],
                               env=dict(os.environ, HOPPER_COUNTER_V1=str(v1), HOPPER_COUNTER_V2=str(v2),
                                        HOPPER_COUNTER_CONFLICT=str(other)))
        vm, = re.findall(r"counter result ([{].*[}])", result)
        report["vm"] = json.loads(vm)
        managed["helpers"]["write_json"](out / "shared.json", report)
        print(report, flush=True)
    finally:
        path.write_bytes(original)
        if created:
            test.unlink(missing_ok=True)


def verify(report):
    vm = report["vm"]
    assert (vm["instanceBytes"], vm["recordBytes"]) == (9, 8)
    assert vm["validBumps"] + vm["onCurve"] == 256
    assert vm["refusals"] == 4 + 1 + 32 + 3 * (64 + 255) + 1 + 2 * vm["onCurve"]
    assert vm["writerConflicts"] == 3
    word, layout, key = report["revision"]["ids"]
    assert report["conflict"]["ids"][0] == word
    assert report["conflict"]["ids"][1] != layout
    assert report["conflict"]["ids"][2] == key
    assert len(bytes.fromhex(layout)) == 8
    count = vm["sharedInstances"]
    assert count == vm["rentParityCount"] + 1
    assert vm["totalRent"] == vm["minimumLamports"] * count + vm["sharedLamports"]
    assert vm["peerTotalRent"] == vm["peerMinimumLamports"] * count
    assert vm["totalRent"] < vm["peerTotalRent"]
    assert vm["totalRent"] - vm["minimumLamports"] == vm["peerTotalRent"] - vm["peerMinimumLamports"]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path)
    parser.add_argument("--grid", type=Path)
    parser.add_argument("--peer-checkout", type=Path)
    parser.add_argument("--source", action="store_true")
    args = parser.parse_args()
    out = args.out.resolve() if args.out else None
    grid = args.grid.resolve() if args.grid else None
    command = [sys.executable, str(PREVIOUS)]
    if grid:
        command.extend(["--grid", str(grid)])
    if out:
        command.extend(["--out", str(out)])
    if args.peer_checkout:
        if not grid or not out or out.exists():
            parser.error("supply a complete --grid and a fresh --out directory")
        command.extend(["--peer-checkout", str(args.peer_checkout.resolve())])
    subprocess.run(command, check=True)
    if args.peer_checkout:
        os.chdir(out / "sources")
        exercise(out, grid)
    pins = read(HERE / "verification.json")
    if args.source:
        for file, digest in pins["sourceSha256LF"].items():
            assert hashlib.sha256((ROOT / file).read_bytes().replace(b"\r\n", b"\n")).hexdigest() == digest, file
    report = read(HERE / "shared.json")
    verify(report)
    assert report == pins["shared"]
    if grid:
        assert sha(grid / "grid/counter/hopper/counter_hopper.so") == report["original"]["sha256"]
    if out:
        assert read(out / "shared.json") == report
        for label in ("revision", "conflict"):
            assert sha(out / label / "counter_hopper.so") == report[label]["sha256"]
    print("Shared revisions, held records, rent and upgrade receipts verified.")


if __name__ == "__main__":
    main()
