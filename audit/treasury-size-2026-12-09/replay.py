"""Replay Hopper's two larger default ELF files with the pinned Pina verifier."""
import argparse
import hashlib
import json
import subprocess
from pathlib import Path


def run_flow(verifier, elf, recorded, case):
    result = json.loads(subprocess.check_output(
        [str(verifier.resolve()), "--so", str(elf.resolve()), *recorded["verifierArgs"]]
    ))
    if result["case"] != case or result["program_id"] != recorded["program_id"]:
        raise SystemExit(f"{elf}: the verifier ran a different program or workload")
    if result["bytes"] != elf.stat().st_size:
        raise SystemExit(f"{elf}: verifier and filesystem disagree on ELF size")
    return result


def replay_peer(verifier, directory, case, name, recorded):
    folder = directory / case / name
    binaries = [path for path in folder.glob("*.so")
                if hashlib.sha256(path.read_bytes()).hexdigest() == recorded["sha256"]]
    if len(binaries) != 1:
        raise SystemExit(f"{folder}: expected one ELF with the recorded SHA-256")
    result = run_flow(verifier, binaries[0], recorded, case)
    if result["bytes"] != recorded["bytes"] or result["instructions"] != recorded["instructions"]:
        raise SystemExit(f"{case}/{name}: pinned ELF did not reproduce the recorded flow")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verifier", required=True, type=Path)
    parser.add_argument("--treasury", required=True, type=Path)
    parser.add_argument("--vault", required=True, type=Path)
    parser.add_argument("--evidence", type=Path, default=Path(__file__).with_name("flows.json"),
                        help="Comparison JSON containing the pinned peers and Hopper baseline")
    parser.add_argument("--peer-dir", type=Path,
                        help="Also replay the pinned ELFs under <directory>/<case>/<framework>/*.so")
    parser.add_argument("--require-all", action="store_true",
                        help="Require strictly fewer CU than every peer on every instruction")
    args = parser.parse_args()
    evidence = json.loads(args.evidence.read_text(encoding="utf-8"))
    misses = []
    for case, elf in (("treasury", args.treasury), ("vault", args.vault)):
        rows = evidence["workloads"][case]
        recorded = rows["hopper"]
        result = run_flow(args.verifier, elf, recorded, case)
        size = result["bytes"]
        instructions = result["instructions"]
        if [row["name"] for row in instructions] != [row["name"] for row in recorded["instructions"]]:
            raise SystemExit(f"{case}: instruction coverage differs from the recorded flow")
        peers = [replay_peer(args.verifier, args.peer_dir, case, name, row) if args.peer_dir else row
                 for name, row in rows.items() if name != "hopper"]
        peer_units = []
        for peer in peers:
            steps = peer["instructions"]
            if any(not step["ok"] for step in steps):
                raise SystemExit(f"{case}: recorded peer flow failed")
            peer_units.append({step["name"]: step["compute_units"] for step in steps})
        smallest_peer = min(row["bytes"] for row in peers)
        print(f"{case}: {size:,} bytes, smallest recorded peer {smallest_peer:,}")
        if size >= smallest_peer:
            raise SystemExit(f"{case}: lost the default executable size lead")
        for actual, prior in zip(instructions, recorded["instructions"]):
            if not actual["ok"]:
                raise SystemExit(f"{case}/{actual['name']}: execution failed")
            best_peer = min(peer[actual["name"]] for peer in peer_units)
            units = actual["compute_units"]
            print(f"  {actual['name']}: {units:,} CU (recorded {prior['compute_units']:,}, best peer {best_peer:,})")
            if units >= best_peer and (args.require_all or prior["compute_units"] < best_peer):
                misses.append(f"{case}/{actual['name']}: {units:,} CU versus best peer {best_peer:,}")
            elif units >= best_peer and units > prior["compute_units"]:
                misses.append(f"{case}/{actual['name']}: the open CU gap grew by {units - prior['compute_units']}")
    if misses:
        raise SystemExit("\n".join(misses))


if __name__ == "__main__":
    main()
