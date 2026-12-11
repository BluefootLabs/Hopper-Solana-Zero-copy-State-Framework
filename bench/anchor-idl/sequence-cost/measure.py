"""Build the same IDL-backed program with two Hopper checkouts and replay it."""

import argparse
import hashlib
import json
import shutil
import struct
import subprocess
from pathlib import Path


SOURCE = Path(__file__).resolve().parent
PROGRAM = json.loads((SOURCE / "idl.json").read_bytes())["address"]


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def cases():
    for count in (0, 1, 8, 64, 128):
        values = b"".join(struct.pack("<Q", i) for i in range(count))
        for path, index in [("extent", 65535)] + ([("last", count - 1)] if count else []):
            yield path, count, struct.pack("<BII", 0, 1, count) + values + struct.pack("<?H", True, index)
        if count >= 2:
            wide = struct.pack("<BQ", 2, 42)
            yield ("wide", count, struct.pack("<BI", 1, count) + wide * (count - 1)
                   + b"\x01" + struct.pack("<H?", count - 1, False))
            for path, first, consume in (("unit", b"\0", False),
                                         ("mixed", struct.pack("<BQ", 2, 42), False),
                                         ("unitSuffix", struct.pack("<BQ", 2, 42), True)):
                yield (path, count, struct.pack("<BI", 1, count) + first + bytes(count - 2)
                       + b"\x01" + struct.pack("<H?", count - 1, consume))


def measure(checkout, directory, verifier, *, source=SOURCE / "program.rs",
            idl=SOURCE / "idl.json", dependency="", inputs=cases):
    directory.mkdir(parents=True)
    (directory / "src").mkdir()
    shutil.copyfile(source, directory / "src/lib.rs")
    shutil.copyfile(idl, directory / "idl.json")
    shutil.copyfile(checkout / "Cargo.lock", directory / "Cargo.lock")
    manifest = directory / "Cargo.toml"
    manifest.write_text(
        '[package]\nname="sequence-cost"\nversion="0.0.0"\nedition="2021"\n'
        '[workspace]\n[lib]\ncrate-type=["cdylib"]\n[dependencies]\n'
        'hopper={package="hopper-lang",features=["proc-macros"],path='
        + json.dumps(checkout.as_posix()) + '}\n' + dependency, encoding="utf-8"
    )
    # Cargo removes unrelated workspace packages from the standalone lockfile.
    subprocess.run(["cargo", "metadata", "--format-version", "1", "--offline",
                    "--manifest-path", manifest], check=True, stdout=subprocess.DEVNULL)
    subprocess.run(["cargo-build-sbf", "--tools-version", "v1.57", "--arch", "v3",
                    "--lto", "--manifest-path", manifest, "--sbf-out-dir", directory,
                    "--", "--locked", "--offline"], check=True)
    elf = directory / "sequence_cost.so"
    rows = []
    for path, count, payload in inputs():
        output = subprocess.check_output([
            verifier, "--so", elf, "--program-id", PROGRAM, "--case", "hello",
            "--hello-data", payload.hex(), "--expect-log", "survey checked",
        ])
        result, = json.loads(output)["instructions"]
        if not result["ok"]:
            raise RuntimeError(f"{path} failed for {count} values")
        rows.append({"count": count, "path": path, "cu": result["compute_units"]})
    return {"elfBytes": elf.stat().st_size, "elfSha256": digest(elf),
            "lockSha256": digest(directory / "Cargo.lock"), "rows": rows}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("before", "after", "out", "verifier"):
        parser.add_argument("--" + arg, type=Path, required=True)
    args = parser.parse_args()
    result = {"programSourceSha256": digest(SOURCE / "program.rs"),
              "idlSha256": digest(SOURCE / "idl.json"), "verifierSha256": digest(args.verifier)}
    for label, checkout in (("before", args.before), ("after", args.after)):
        result[label] = measure(checkout.resolve(), args.out.resolve() / label, args.verifier.resolve())
    if result["before"]["lockSha256"] != result["after"]["lockSha256"]:
        raise RuntimeError("The standalone programs resolved different dependency locks")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
