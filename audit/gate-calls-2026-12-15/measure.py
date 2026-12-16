"""Measure both deployment copies of every pinned compiler image."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import struct
import subprocess

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
DRIVER = runpy.run_path(str(ROOT / "scripts/bench-framework-comparison.py"))


def read(path):
    return json.loads(path.read_bytes())


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def loaded(path):
    b = path.read_bytes()
    count, = struct.unpack_from("<H", b, 56)
    end = max(sum(struct.unpack_from("<Q16xQ", b, 64 + 56 * i + 8)) for i in range(count))
    return b[24:32], b[64:end]


def package(cli, image, output, shorten=False, gate=False, share=False):
    cmd = [cli, "pack", "--compact-headers", "--fold-returns"]
    if shorten:
        cmd.append("--short-loads")
    if gate:
        cmd.append("--gate-calls")
    if share:
        cmd.append("--share-tails")
    run = subprocess.run([*cmd, image, output], capture_output=True, text=True)
    if run.returncode:
        if shorten and not gate and not share and "cannot relocate indirect calls" in run.stderr and not output.exists():
            return False
        raise RuntimeError(run.stderr)
    return True


def observe(observer, so, args):
    run = subprocess.run([observer, "--so", so, *args], capture_output=True, text=True, check=True)
    result = json.loads(run.stdout)
    assert result["bytes"] == so.stat().st_size
    layouts = {}
    for line in run.stderr.splitlines():
        if line.startswith("LAYOUT "):
            _, role, size, rent = line.split()
            layouts[role] = {"bytes": int(size), "minimumLamports": int(rent)}
    return dict(layouts=layouts, instructions=result["instructions"])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("cli", "observer", "verifier", "build", "out"):
        parser.add_argument(arg, type=Path)
    parser.add_argument("links", type=Path)
    parser.add_argument("--share", action="store_true")
    parser.add_argument("optional", type=Path, nargs="+")
    opts = parser.parse_args()
    opts.out.mkdir(parents=True, exist_ok=False)
    images = {digest(p): p for root in (opts.build / "grid", opts.build / "sbf", *opts.optional)
              for p in root.rglob("*.so")}
    results = []

    def measure(case, peer, sha, run, group):
        folder = opts.out / group / case / str(len(results))
        folder.mkdir(parents=True)
        original = images[sha]
        plain, short = folder / "fold.so", folder / "short.so"
        package(opts.cli, original, plain)
        applied = package(opts.cli, original, short, True)
        if not applied:
            short = plain
        link = opts.links / ("relink-" + original.name)
        gate = not applied and link.exists()
        candidate = short
        record = dict(case=case, peer=peer, group=group, source=sha, indirect=not applied)
        if gate or (applied and opts.share):
            candidate = folder / "candidate.so"
            if gate:
                assert loaded(link) == loaded(original)
                record["relocations"] = digest(link)
            package(opts.cli, link if gate else original, candidate, True, gate, opts.share)
        for name, so in (("control", short), ("candidate", candidate)):
            record[name] = dict(bytes=so.stat().st_size, sha256=digest(so), **run(so))
        results.append(record)

    for group, rows in (
        ("grid", read(opts.build / "flows.json")),
        ("optional", read(HERE / "extensions.json") + [read(HERE / "pinocchio-permissions.json")]),
    ):
        for row in rows:
            measure(row["case"], row.get("framework", row.get("peer")),
                    row.get("sha256", row.get("elfSha256")),
                    lambda so: observe(opts.observer, so, row["args"]), group)

    report = read(opts.build / "results.json")
    for case, fixtures in DRIVER["HOPPER_FIXTURES"].items():
        for fixture, row in zip([*fixtures, DRIVER["REFERENCE_FIXTURES"][case]], report[case], strict=True):
            def local(so):
                data = DRIVER["measure"](opts.verifier, case, so, fixture)
                names = ["hello"] if case == "hello" else ["initialize", "increment"]
                steps = [dict(name=k, compute_units=data[k], ok=True) for k in names]
                layouts = {} if case == "hello" else dict(counter=dict(
                    bytes=data["account_size"], minimumLamports=data["minimum_lamports"]))
                return dict(layouts=layouts, instructions=steps)
            measure(case, row["label"], row["elf_sha256"], local, "local")
    (opts.out / "deployments.json").write_text(json.dumps(results, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
