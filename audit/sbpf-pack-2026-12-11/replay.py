"""Compare Hopper and LLVM deployment copies and replay the pinned peer programs."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("hopper", "objcopy", "verifier", "grid", "output"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    fixtures = Path(__file__).resolve().parent.parent / "framework-baseline-2026-12-11"
    baseline = json.loads((fixtures / "verified-flows.json").read_bytes())
    args.output.mkdir(parents=True, exist_ok=False)
    rows = []
    for row in baseline:
        case, peer = row["case"], row["framework"]
        [source] = (args.grid / case / peer).glob("*.so")
        if hashlib.sha256(source.read_bytes()).hexdigest() != row["sha256"]:
            raise ValueError(f"{case}/{peer}: source ELF differs from the pinned build")
        out = args.output / case / peer
        out.mkdir(parents=True)
        llvm, packed = out / "llvm.so", out / source.name
        subprocess.run([args.objcopy, "--strip-sections", source, llvm], check=True)
        subprocess.run([args.hopper, "pack", source, packed], check=True)
        image = packed.read_bytes()
        if image != llvm.read_bytes():
            raise ValueError(f"{case}/{peer}: output differs from LLVM")
        run = subprocess.run([args.verifier, "--so", packed, *row["args"]],
                             check=True, capture_output=True, text=True)
        report = json.loads(run.stdout)
        layouts = {}
        for line in run.stderr.splitlines():
            if line.startswith("LAYOUT "):
                _, role, size, rent = line.split()
                layouts[role] = dict(bytes=int(size), minimumLamports=int(rent))
        if report["instructions"] != row["instructions"] or layouts != row["layouts"]:
            raise ValueError(f"{case}/{peer}: instruction results or account cost changed")
        rows.append(dict(case=case, framework=peer, sourceBytes=row["bytes"],
                         sourceSha256=row["sha256"], packedBytes=len(image),
                         packedSha256=hashlib.sha256(image).hexdigest()))
    (args.output / "results.json").write_text(json.dumps(rows, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
