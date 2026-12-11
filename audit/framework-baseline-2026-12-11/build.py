"""Build the four comparison workloads from a pinned Hopper and Pina checkout."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("hopper", type=Path)
    parser.add_argument("pina", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--peers", nargs="+", default=["pina", "pinocchio", "quasar", "anchor_v1",
                                                       "anchor_v2", "pina-alt", "hopper"])
    args = parser.parse_args()
    env = dict(os.environ, CARGO_PROFILE_RELEASE_LTO="fat", CARGO_PROFILE_RELEASE_OPT_LEVEL="3",
               CARGO_PROFILE_RELEASE_CODEGEN_UNITS="1", CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS="false")
    rows = []
    for case in ["hello", "counter", "vault", "treasury"]:
        for peer in args.peers:
            folder = "pina" if peer == "pina-alt" else peer
            root = args.hopper / "bench" if peer == "hopper" else args.pina / "benchmarks"
            manifest = (root / "framework-comparison/programs" / case / folder / "Cargo.toml").resolve()
            lock = args.hopper / "Cargo.lock" if peer == "hopper" else manifest.with_name("Cargo.lock")
            out = (args.output / "grid" / case / peer).resolve()
            out.mkdir(parents=True, exist_ok=True)
            features = []
            if peer == "pina-alt":
                features = ["benchmark-unchecked" if case == "hello" else "simd-0312"]
            cmd = ["cargo-build-sbf", "--tools-version", "v1.57", "--arch", "v3", "--lto",
                   "--manifest-path", str(manifest), "--sbf-out-dir", str(out), "--", "--locked"]
            if features:
                cmd += ["--features", ",".join(features)]
            with (out / "build.log").open("w", encoding="utf8") as log:
                subprocess.run(cmd, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
            log_text = (out / "build.log").read_text(encoding="utf8", errors="replace")
            if "overflows the maximum allowed frame space" in log_text or any(
                "Stack offset" in line and "exceeded" in line for line in log_text.splitlines()
            ):
                raise ValueError(f"stack frame overflow in {case}/{peer}")
            elf = out / f"{case}_{folder}.so"
            rows.append(dict(case=case, framework=peer, ok=True, features=features,
                             lockSha256=sha(lock), bytes=elf.stat().st_size, sha256=sha(elf)))
    (args.output / "builds.json").write_text(json.dumps(rows, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
