"""Replay signed inventory, quote or settlement transactions through Agave's thread-aware account locks."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
LOCK_API_BY_HASH = {
    "ed1b5813fbbd5103c012a42b8c6d100a4a03fe659b47f9c7ce6e1fa1bc58aaf2": [],
    "63b99fa562a1476c828db1c87f6e889391549308ce99fefdd8caa3e81f06250b": ["--features", "separate-lock-iterators"],
}

def check_planner(topology, receipts, manifest, fixture):
    report = json.loads(receipts.read_text(encoding="utf-8"))
    one, four = report["placements"]
    assert [one["lanes"], four["lanes"]] == [1, 4]
    ids = [record["id"] for record in four["bound"]]
    payers = [tx["locks"][0]["key"] for tx in four["updates"]]
    assert len(ids) == 2 and payers[0] != payers[1]
    for sponsors, expected_lanes in [(payers, 4), ([payers[0], payers[0]], 1)]:
        workload = fixture / "workload.json"
        workload.write_text(json.dumps({"maxPages": 2, "windows": [ids],
                                        "feePayers": [sponsors]}), encoding="utf-8")
        result = json.loads(subprocess.check_output(
            [str(topology), "index-plan", str(manifest), "Inventory", str(workload)], cwd=ROOT))
        assert result["selectedLanes"] == expected_lanes
        for placement in (one, four):
            candidate = next(c for c in result["candidates"] if c["lanes"] == placement["lanes"])
            assert candidate["pages"] == len(placement["stored"])
            assert candidate["pageConflictingPairs"] == int(bool(placement["conflict"]))
            expected = bool(placement["conflict"]) or sponsors[0] == sponsors[1]
            assert candidate["conflictingPairs"] == int(expected)
        print(f"Planner selected {expected_lanes} lane(s) with {len(set(sponsors))} fee payer(s).")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("agave", type=Path, help="Agave checkout with the pinned scheduling-utils lock implementation")
    parser.add_argument("receipts", type=Path)
    parser.add_argument("--topology", type=Path, help="compare the placement planner with the verified lock replay")
    parser.add_argument("--manifest", type=Path, help="four-lane manifest matching the receipts")
    args = parser.parse_args()
    if (args.topology is None) != (args.manifest is None):
        parser.error("pass --topology and --manifest together")
    source = (args.agave / "scheduling-utils/src/thread_aware_account_locks.rs").resolve(strict=True)
    source_hash = hashlib.sha256(source.read_bytes().replace(b"\r\n", b"\n")).hexdigest()
    if source_hash not in LOCK_API_BY_HASH:
        raise ValueError("Agave lock implementation differs from the studied revision")
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target, prefix="agave-lock-replay-") as tmp:
        fixture = Path(tmp)
        (fixture / "Cargo.toml").write_text("""[package]
name = "record-lock-replay"
version = "0.0.0"
edition = "2021"
publish = false
[workspace]
[features]
separate-lock-iterators = []
[[bin]]
name = "record-lock-replay"
path = "replay.rs"
[dependencies]
ahash = "=0.8.12"
base64 = "0.22"
bincode = "=1.3.3"
serde_json = "1"
solana-pubkey = "=4.2.1"
solana-transaction = { version = "=4.1.4", features = ["serde","verify"] }
""", encoding="utf-8")
        shutil.copyfile(ROOT / "Cargo.lock", fixture / "Cargo.lock")
        shutil.copyfile(ROOT / "scripts/record-scheduler-replay.rs", fixture / "replay.rs")
        env = {**os.environ, "HOPPER_AGAVE_LOCK_SOURCE": str(source)}
        env.setdefault("CARGO_TARGET_DIR", str(target / "record-transitions/scheduler-host"))
        subprocess.run(["cargo", "run", "--quiet", "--manifest-path", str(fixture / "Cargo.toml"),
                        *LOCK_API_BY_HASH[source_hash], "--", str(args.receipts.resolve())], cwd=ROOT, env=env, check=True)
        if args.topology:
            manifest = args.manifest.resolve(strict=True)
            expected = json.loads(args.receipts.read_text(encoding="utf-8"))["placements"][1]["manifestSha256"]
            digest = hashlib.sha256(manifest.read_bytes()).hexdigest()
            if digest != expected:
                raise ValueError("manifest bytes differ from the four-lane build used on devnet")
            check_planner(args.topology.resolve(strict=True), args.receipts, manifest, fixture)


if __name__ == "__main__":
    main()
