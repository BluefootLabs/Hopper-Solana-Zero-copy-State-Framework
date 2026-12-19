"""Check recorded costs, replay both revisions, and verify the original ELFs."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import struct

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OLD = HERE.parent / "shared-revision-2026-12-17"
GRID = HERE.parent / "header-forms-2026-12-16"
ORIGIN = HERE.parent / "origin-cost-2026-12-16"
shared = runpy.run_path(str(OLD / "check.py"))
grant = shared["prior"]
origin = grant["prior"]
read = shared["read"]
sha = shared["sha"]


def check_constants(grid, file, positions, previous_hash):
    """Reverse the .rodata permutation and its three LDDW references."""
    buf = bytearray((grid / "sbf/v3" / file).read_bytes())
    ro = struct.unpack_from("<Q", buf, 72)[0]
    code = struct.unpack_from("<Q", buf, 128)[0]
    at = code - 72
    marker, init, log = (b"ProgramDerivedAddress", b"Counter initialized", b"Counter incremented")
    assert buf[at:code] == b"".join(s.ljust(24, b"\0") for s in (marker, init, log))
    for pos in positions:
        assert buf[pos - 4] == 0x18 and (pos - 4 - code) % 8 == 0
        offset = struct.unpack_from("<I", buf, pos)[0] - (at - ro)
        assert offset in (0, 24, 48)
        struct.pack_into("<I", buf, pos, at - ro + (offset - 24) % 72)
    buf[at:code] = buf[at + 24:code] + buf[at:at + 24]
    assert hashlib.sha256(buf).hexdigest() == previous_hash, file


def compare_grid(folder, binaries=False):
    old = read(GRID / "results.json")
    now = read(folder / "results.json")
    builds = read(folder / "builds.json")
    flows = read(folder / "flows.json")
    pins = read(HERE / "verification.json")
    assert now["lockfile_sha256"] == pins["lockSha256"]
    assert now["peer_grid"]["flows_sha256"] == pins["artifacts"]["flows.json"]
    assert len(builds) == len(flows) == 28
    for name, rows in [("builds", builds), ("flows", flows)]:
        for a, b in zip(read(GRID / (name + ".json")), rows, strict=True):
            if a["framework"] == "hopper":
                if name == "builds":
                    a["lockSha256"] = now["lockfile_sha256"]
                if a["case"] == "counter":
                    a["sha256"] = read(HERE / "shared.json")["original"]["sha256"]
            assert a == b, (name, a["case"], a["framework"])
    for a, b in zip(old["counter"], now["counter"], strict=True):
        if a["elf_sha256"] != b["elf_sha256"]:
            offsets = {
                "counter_hopper.so": (1460, 2164, 2468),
                "counter_hopper_seeded.so": (828, 1908, 2796),
            }[a["so"]]
            if binaries:
                check_constants(folder, a["so"], offsets, a["elf_sha256"])
            a["elf_sha256"] = b["elf_sha256"]
    for key in ("generated", "source_commit", "source_tree_clean", "lockfile_sha256"):
        old[key] = now[key]
    old["peer_grid"]["flows_sha256"] = now["peer_grid"]["flows_sha256"]
    assert old == now
    if binaries:
        saved = read(HERE / "results.json")
        assert all(saved[k] == v for k, v in now.items()
                   if k not in ("generated", "source_commit", "source_tree_clean"))
        for row in builds:
            folder_so = folder / "grid" / row["case"] / row["framework"]
            assert any(sha(p) == row["sha256"] for p in folder_so.glob("*.so")), folder_so
        for case in ("counter", "hello"):
            for row in now[case]:
                assert any(sha(p) == row["elf_sha256"] for p in (folder / "sbf").rglob(row["so"]))


def compare_shared():
    before = read(OLD / "shared.json")
    after = read(HERE / "shared.json")
    shared["verify"](after)
    assert after["original"]["bytes"] == before["original"]["bytes"]
    assert after["original"]["sha256"] == read(HERE / "report.json")["fixtures"]["counter"]["sha256"]
    for key in ("revision", "conflict"):
        assert after[key]["bytes"] < before[key]["bytes"]
        assert after[key]["ids"] == before[key]["ids"]
    for field in ("registerCu", "upgradeCu", "readCu", "incrementCu"):
        assert after["vm"][field] < before["vm"].pop(field)
        del after["vm"][field]
    assert all(a < b for a, b in zip(after["vm"].pop("prefundedCu"),
                                     before["vm"].pop("prefundedCu"), strict=True))
    assert after["vm"] == before["vm"]
    report = read(HERE / "report.json")
    previous = read(ORIGIN / "report.json")
    previous["fixtures"]["counter"]["sha256"] = report["fixtures"]["counter"]["sha256"]
    assert previous == report
    assert origin["managed"]["verify"](report) == (HERE / "scorecard.md").read_text(encoding="utf-8")


def check_export(out):
    """The same release manifest, with and without client role binding."""
    driver = shared["managed"]
    assert Path.cwd() == (out / "sources").resolve() and Path.cwd() != ROOT
    fixture = driver["fixture"]("counter") / "src/lib.rs"
    original = fixture.read_bytes()
    source = (OLD / "counter.rs").read_text(encoding="utf-8")
    pair = {}
    try:
        for label, extra in (("manual", ""), ("automatic", ", revisions = [record = CURRENT]")):
            fixture.write_text(source + "\nhopper::program_manifest! { program = counter_program, "
                               "layouts = [Counter]" + extra + " }\n", encoding="utf-8")
            _, pair[label] = driver["build"]("counter", out / label)
            manifest = driver["helpers"]["export"]("counter")["counter"]
            driver["helpers"]["write_json"](out / label / "manifest.json", manifest)
        assert pair["manual"] == pair["automatic"]
        print(pair, flush=True)
    finally:
        fixture.write_bytes(original)


def verify_export(out, pins):
    key = read(HERE / "shared.json")["vm"]["record"]
    manual = read(out / "manual/manifest.json")
    automatic = read(out / "automatic/manifest.json")
    for label in ("manual", "automatic"):
        elf = out / label / "counter_hopper.so"
        assert sha(elf) == pins["manifestElf"]["sha256"]
        assert elf.stat().st_size == pins["manifestElf"]["bytes"]
    assert [ix["name"] for ix in automatic["instructions"]] == ["register", "increment", "upgrade", "check"]
    for ix in automatic["instructions"]:
        account, = [a for a in ix["accounts"] if a["name"] == "record"]
        assert account.pop("address") == key
        assert not account["signer"] and account["writable"] == (ix["name"] == "register")
    assert automatic == manual


def compare_cli(cli, out, pins):
    import subprocess

    manifest = "@" + str(out / "automatic/manifest.json")
    record = read(HERE / "shared.json")["vm"]["record"]
    for target, pin in pins["cli"].items():
        flag = "rust" if target == "rust-client" else target
        def generate(*args):
            return subprocess.check_output([cli, *args, manifest], encoding="utf-8")
        a = generate("compile", "--emit", target)
        b = generate("client", "gen", "--" + flag)
        assert a.rstrip() == b.rstrip(), target
        assert a.count(record) == pin["recordKeys"] == 4
        assert hashlib.sha256(a.encode()).hexdigest() == pin["sha256LF"], target


def replay(out, checkout, grid):
    previous = Path.cwd()
    try:
        shared["managed"]["replay"](out, checkout)
        origin["curve_matrix"](out)
        origin["check_guide"](out)
        grant["exercise"](out)
        shared["exercise"](out, grid)
        check_export(out)
    finally:
        os.chdir(previous)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--source", action="store_true")
    parser.add_argument("--cli", type=Path)
    parser.add_argument("--grid", type=Path)
    parser.add_argument("--out", type=Path)
    parser.add_argument("--peer-checkout", type=Path)
    args = parser.parse_args()
    pins = read(HERE / "verification.json")
    for name, digest in pins["artifacts"].items():
        assert sha(HERE / name) == digest, name
    if args.source:
        for file, digest in pins["sourceSha256LF"].items():
            assert hashlib.sha256((ROOT / file).read_bytes().replace(b"\r\n", b"\n")).hexdigest() == digest, file
    compare_grid(HERE)
    compare_shared()
    if args.grid:
        compare_grid(args.grid.resolve(), binaries=True)
    if args.peer_checkout:
        if not args.grid or not args.out or args.out.exists():
            parser.error("replay needs --grid and a fresh --out directory")
        replay(args.out.resolve(), args.peer_checkout.resolve(), args.grid.resolve())
    if args.cli and not args.out:
        parser.error("--cli needs the exported manifests in --out")
    if args.out:
        verify_export(args.out, pins)
        if args.cli:
            compare_cli(args.cli, args.out.resolve(), pins)
        for file in ("shared.json", "report.json"):
            assert read(args.out / file) == read(HERE / file), file
        for file in ("diagnostics.json", "curve.json"):
            assert read(args.out / file) == read(ORIGIN / file), file
        assert read(args.out / "grant.json") == grant["check_grant"]()
        for label in ("revision", "conflict"):
            assert sha(args.out / label / "counter_hopper.so") == read(HERE / "shared.json")[label]["sha256"]
    print("Shared revisions, managed controls and 28 comparison rows verified.")


if __name__ == "__main__":
    main()
