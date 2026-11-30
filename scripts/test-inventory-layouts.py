"""Build both placements of the inventory transition and compare them in Mollusk."""
import os
from pathlib import Path
import subprocess


ROOT = Path(__file__).resolve().parents[1]


def main():
    env = os.environ.copy()
    for lanes, features in ((1, ["--features", "linear"]), (4, [])):
        dest = ROOT / "target" / "record-transitions" / str(lanes)
        subprocess.run(
            ["cargo", "build-sbf", "--arch", "v3", "--manifest-path",
             "examples/hopper-indexed-inventory/Cargo.toml", "--sbf-out-dir", str(dest),
             *features, "--", "--locked"],
            cwd=ROOT, env={**env, "CARGO_TARGET_DIR": str(ROOT / "target")}, check=True,
        )
        env[f"HOPPER_INVENTORY_ELF_{lanes}"] = str(dest / "hopper_indexed_inventory.so")
    subprocess.run(
        ["cargo", "test", "--locked", "-p", "hopper-framework-verifier",
         "--test", "inventory_layouts_sbf", "--", "--ignored", "--nocapture"],
        env=env, cwd=ROOT, check=True,
    )


if __name__ == "__main__":
    main()
