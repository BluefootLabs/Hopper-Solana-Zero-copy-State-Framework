"""Build the three lazy-dispatch fixtures and report verified Mollusk results as JSON."""

import hashlib
import json
import os
from pathlib import Path
import subprocess


HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
OUT = ROOT / "target" / "lazy-dispatch"
PROGRAM_ID = "DCF5KBmtQ9ryDC7mQezKLwuJHem6coVUCmKkw37M9J4A"
FIXTURES = [
    ("hopper", HERE, "hopper_lazy_dispatch_bench", []),
    ("pinocchio", HERE / "pinocchio", "pinocchio_lazy_dispatch_bench", []),
    ("quasar", HERE / "quasar", "quasar_dispatch_bench", []),
]


def measure():
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "-p", "hopper-framework-verifier",
         "--target-dir", str(target)],
        cwd=ROOT, check=True,
    )
    verifier = ROOT / target / "release" / ("framework-verifier.exe" if os.name == "nt" else "framework-verifier")
    results = {}
    for name, directory, crate, flags in FIXTURES:
        output = OUT / name
        subprocess.run(
            ["cargo", "build-sbf", "--manifest-path", str(directory / "Cargo.toml"),
             "--arch", "v3", "--lto", "--sbf-out-dir", str(output), *flags, "--", "--locked"],
            cwd=ROOT, check=True,
        )
        elf = output / (crate + ".so")
        artifact = elf.read_bytes()
        units = {}
        for count in (1, 8, 32, 64):
            raw = subprocess.check_output(
                [str(verifier), "--so", str(elf), "--program-id", PROGRAM_ID, "--case", "hello",
                 "--hello-data", "07", "--hello-accounts", str(count), "--expect-log", "lazy dispatch"],
                cwd=ROOT, text=True,
            )
            step, = json.loads(raw)["instructions"]
            if not step["ok"]:
                raise RuntimeError(f"{name} failed with {count} accounts")
            units[count] = step["compute_units"]
        results[name] = {"elf_bytes": len(artifact), "sha256": hashlib.sha256(artifact).hexdigest(),
                         "compute_units_by_account_count": units}
    return results


if __name__ == "__main__":
    print(json.dumps(measure(), indent=2))
