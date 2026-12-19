"""Rebuild the public ports and starters and replay Pina's accepted flows."""
import argparse
import json
import re
import runpy
import subprocess
from pathlib import Path

from check import HERE, ROOT, digest, read


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cli", type=Path, required=True)
    parser.add_argument("--grid", type=Path, help="also compare refused counter calls")
    parser.add_argument("--peer-checkout", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    cli = args.cli.resolve()
    peer = args.peer_checkout.resolve()
    folder = args.out.resolve()
    folder.mkdir(parents=True, exist_ok=False)
    pins = read(HERE / "verification.json")
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=peer, text=True)
    assert revision.strip() == pins["peer"]["fixture_commit"]
    assert not subprocess.check_output(["git", "status", "--porcelain"], cwd=peer)
    bench = runpy.run_path(str(ROOT / "scripts/bench-framework-comparison.py"))
    manifest = bench["prepare_observer"](peer, folder / "observer")
    observer = ["cargo", "run", "--quiet", "--locked", "--offline",
                "--manifest-path", manifest, "--bin", "peer-observer", "--"]
    flows = {r["case"] + "-pinocchio": r for r in read(HERE / "ports.json")}
    checks = read(HERE / "compilation.json")
    for name, build in read(HERE / "programs.json").items():
        destination = folder / name
        if name.startswith("init-"):
            command = [cli, "init", destination, "--template", name[5:], "--local-path",
                       ROOT, "--no-git", "--yes"]
        else:
            case = flows[name]["case"]
            source = peer / "benchmarks/framework-comparison/programs" / case / "pinocchio"
            for file, expected in checks[name]["inputs"].items():
                assert digest(source / file, True) == expected, file
            command = [cli, "port", "--source", source, "--out", destination, "--local-hopper", ROOT]
        subprocess.run(command, check=True)
        subprocess.run(["cargo", "check", "--offline", "--lib"], cwd=destination, check=True)
        for file, expected in checks[name]["outputs"].items():
            if file.endswith(".rs") or file == "Cargo.lock":
                assert digest(destination / file, True) == expected, (name, file)
        images = destination / "sbf"
        images.mkdir()
        bench["build_fixture"](destination / "Cargo.toml", images, "")
        image, = images.glob("*.so")
        assert digest(image) == build["sha256"] and image.stat().st_size == build["bytes"], name
        if name in flows:
            before = flows[name]["original"]
            result = subprocess.run([*observer, "--so", image, *before["args"]], check=True,
                                    text=True, capture_output=True)
            actual = json.loads(result.stdout)["instructions"]
            assert actual == flows[name]["sourcePort"]["instructions"], name
            layouts = {role: {"bytes": int(n), "minimumLamports": int(lamports)}
                       for role, n, lamports in re.findall(
                           r"^LAYOUT (\S+) (\d+) (\d+)", result.stderr, re.MULTILINE)}
            assert layouts == before["layouts"], name
        if name == "counter-pinocchio" and args.grid:
            original = args.grid / "grid/counter/pinocchio/counter_pinocchio.so"
            assert digest(original) == before["sha256"]
            test = folder / "observer/src/bin/refusals.rs"
            test.parent.mkdir(exist_ok=True)
            test.write_bytes((HERE / "refusals.rs").read_bytes())
            result = subprocess.run([
                "cargo", "run", "--locked", "--offline", "--manifest-path",
                manifest, "--bin", "refusals", "--", original, image
            ], text=True, capture_output=True, check=True)
            actual = []
            for line in result.stdout.splitlines():
                if line.startswith("REFUSAL "):
                    _, case, error, a, b = line.split()
                    actual.append({"input": case, "error": error,
                                   "pinocchioCU": int(a), "portCU": int(b)})
            assert actual == read(HERE / "refusals.json")
        print(name, "verified", flush=True)


if __name__ == "__main__":
    main()
