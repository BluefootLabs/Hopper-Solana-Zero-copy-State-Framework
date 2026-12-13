"""Rebuild the recorded program inventory on a control or candidate checkout."""
from pathlib import Path
import argparse
import hashlib
import json
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("checkout", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--cycle", choices=["first", "final"], default="final")
    parser.add_argument("--compare", choices=["control", "candidate"], default="candidate")
    args = parser.parse_args()
    root = args.checkout.resolve()
    output = args.out.resolve()
    audit = Path(__file__).resolve().parent
    if args.cycle == "final":
        audit = audit / "paired-guard"
    rows = json.loads((audit / "program-sizes.json").read_bytes())
    if len({row["package"] for row in rows}) != len(rows) or len(rows) != 87:
        raise ValueError("Expected the 87-program inventory")
    measured = []
    for row in rows:
        folder = output / row["package"]
        folder.mkdir(parents=True, exist_ok=False)
        manifest = root / row["manifest"]
        with (folder / "build.log").open("wb") as log:
            subprocess.run(["cargo-build-sbf", "--manifest-path", manifest, "--arch", "v3",
                            "--sbf-out-dir", folder, "--tools-version", "v1.57", "--", "--locked",
                            "-j", "1", "--offline"], cwd=root, stdout=log, stderr=subprocess.STDOUT, check=True)
        messages = (folder / "build.log").read_bytes()
        if b"overflows the maximum allowed frame space" in messages or any(
                b"Stack offset" in line and b"exceeded" in line for line in messages.splitlines()):
            raise ValueError(f"Stack frame overflow in {manifest}")
        [elf] = folder.glob("*.so")
        digest = hashlib.sha256(elf.read_bytes()).hexdigest()
        size = elf.stat().st_size
        measured.append(dict(package=row["package"], sha256=digest, bytes=size,
                             reproduced=digest == row[args.compare + "Sha256"],
                             delta=size - row["controlBytes"]))
    (output / "replay.json").write_text(json.dumps(measured, indent=2) + "\n", encoding="utf8")
    changed = [r["package"] for r in measured if not r["reproduced"] or r["delta"] > 0]
    if changed:
        raise SystemExit(f"Check replay.json for {changed}")
    print(len(measured), "images reproduced")


if __name__ == "__main__":
    main()
