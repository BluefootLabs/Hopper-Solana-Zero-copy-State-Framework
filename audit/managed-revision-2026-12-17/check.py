"""Compile a managed grant lifecycle in the disposable managed comparison tree."""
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
CHECK = HERE.parent / "origin-cost-2026-12-16/check.py"
prior = runpy.run_path(str(CHECK))
managed = runpy.run_path(str(prior["BEFORE"] / "replay.py"))
driver = managed["driver"]
read = prior["read"]


def exercise(out, *, pin_header11=False):
    assert Path.cwd() == (out / "sources").resolve() and Path.cwd() != ROOT
    path = managed["fixture"]("vault") / "src/lib.rs"
    test = Path("bench/framework-comparison/verifier/tests/managed_grant.rs")
    created = False
    original = path.read_bytes()
    try:
        name = "grant-pinned" if pin_header11 else "grant"
        grant = (HERE / "grant.rs").read_text(encoding="utf-8")
        if pin_header11:
            assert grant.count("#[account(version = ") == 2
            grant = grant.replace("#[account(version = ", "#[account(header11, version = ")
        path.write_text(grant, encoding="utf-8")
        elf, record = managed["build"]("vault", out / name)
        # Derive the client constants from the same declarations on the host.
        with path.open("a", encoding="utf-8") as handle:
            handle.write("""
#[test]
fn print_ids() {
    println!("GRANT {:?} {:?} {:?}", Grant::BOUND_SEED, Active::LAYOUT_ID, Closed::LAYOUT_ID);
}
""")
        output = driver["run"](["cargo", "test", "--locked", "--lib", "-p", "vault-hopper",
                                "print_ids", "--", "--nocapture"])
        ids, = re.findall(r"GRANT (\[.*?\]) (\[.*?\]) (\[.*?\])", output)
        record["ids"] = [bytes(json.loads(row)).hex() for row in ids]
        source = (HERE / "lifecycle.rs").read_text(encoding="utf-8")
        for token, value in zip(("WORD_BYTES", "ACTIVE_ID", "CLOSED_ID"), ids, strict=True):
            assert token in source
            source = source.replace(token, value)
        with test.open("x", encoding="utf-8") as handle:
            created = True
            handle.write(source)
        result = driver["run"](["cargo", "test", "--locked", "-p", "hopper-framework-verifier",
                                "--features", "header0", "--test", "managed_grant", "--", "--nocapture"],
                               env=dict(os.environ, HOPPER_GRANT_SBF=str(elf)))
        vm, = re.findall(r"grant result ([{].*[}])", result)
        record["vm"] = json.loads(vm)
        managed["helpers"]["write_json"](out / f"{name}.json", record)
        print(record, flush=True)
    finally:
        path.write_bytes(original)
        if created:
            test.unlink(missing_ok=True)


def check_grant():
    grant = read(HERE / "grant.json")
    proof = read(HERE / "verification.json")
    assert hashlib.sha256((HERE / "grant.json").read_bytes().replace(b"\r\n", b"\n")).hexdigest() == proof["grantSha256LF"]
    assert grant["bytes"] > 0 and len(bytes.fromhex(grant["sha256"])) == 32
    seed, active, closed = map(bytes.fromhex, grant["ids"])
    assert seed[:-8] == b"grant" and len(active) == len(closed) == 8
    assert len({seed[-8:], active, closed}) == 3
    before = proof["before"]["grant"]
    assert grant["ids"] == before["ids"] and grant["bytes"] < before["bytes"]
    vm = grant["vm"]
    assert vm.keys() == before["vm"].keys()
    for key, value in vm.items():
        previous = before["vm"][key]
        if key.endswith("Cu"):
            assert value <= previous, key
        else:
            assert value == previous, key
    assert vm["accountBytes"] == 3 * 8 + 2 * 32 + 1
    assert vm["minimumLamports"] == (128 + vm["accountBytes"]) * 2575
    assert vm["bump"] == 255 and vm["onCurve"] > 0 and vm["validLowerBumps"] > 0
    assert vm["onCurve"] + vm["validLowerBumps"] == 254
    assert vm["refusals"] == 934
    for step in ("init", "upgrade", "read", "update", "settle", "readSettled"):
        assert vm[step + "Cu"] > 0
    return grant


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path)
    parser.add_argument("--grid", type=Path)
    parser.add_argument("--peer-checkout", type=Path)
    parser.add_argument("--source", action="store_true")
    args = parser.parse_args()
    out = args.out.resolve() if args.out else None
    command = [sys.executable, str(CHECK)]
    if args.grid:
        command.extend(["--grid", str(args.grid.resolve())])
    if out:
        command.extend(["--out", str(out)])
    if args.peer_checkout:
        if not out or out.exists():
            parser.error("choose a fresh --out directory for the replay")
        command.extend(["--peer-checkout", str(args.peer_checkout.resolve())])
    subprocess.run(command, check=True)
    if args.peer_checkout:
        os.chdir(out / "sources")
        exercise(out)
    if args.source:
        for file, digest in read(HERE / "verification.json")["sourceSha256LF"].items():
            assert hashlib.sha256((ROOT / file).read_bytes().replace(b"\r\n", b"\n")).hexdigest() == digest, file
    record = check_grant()
    if out:
        assert read(out / "grant.json") == record
        binary = out / "grant/vault_hopper.so"
        assert binary.stat().st_size == record["bytes"]
        assert hashlib.sha256(binary.read_bytes()).hexdigest() == record["sha256"]
    print("Grant lifecycle and both comparison scorecards verified.")


if __name__ == "__main__":
    main()
