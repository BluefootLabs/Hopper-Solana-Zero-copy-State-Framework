"""Build the five trusted Rust links with the benchmark platform tools."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]
TARGET = "sbpfv3-solana-solana"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tools", type=Path, help="platform-tools v1.57 directory")
    parser.add_argument("target", type=Path, help="cargo target directory")
    parser.add_argument("out", type=Path, help="new directory for unstripped links")
    args = parser.parse_args()
    rust = args.tools.resolve() / "rust/bin"
    cargo = rust / ("cargo.exe" if os.name == "nt" else "cargo")
    env = os.environ.copy()
    env.update(
        PATH=os.pathsep.join(map(str, [rust, args.tools.resolve() / "llvm/bin", env["PATH"]])),
        RUSTC=str(rust / ("rustc.exe" if os.name == "nt" else "rustc")),
        CARGO_TARGET_DIR=str(args.target.resolve()),
        CARGO_PROFILE_RELEASE_LTO="fat",
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS="1",
        CARGO_PROFILE_RELEASE_OPT_LEVEL="3",
        CARGO_PROFILE_RELEASE_OVERFLOW_CHECKS="false",
        RUSTFLAGS="-Zremap-cwd-prefix= -C embed-bitcode=yes -C lto=fat -C link-arg=-z -C link-arg=defs",
    )
    args.out.mkdir(parents=True)
    for package in ("vault-hopper", "treasury-hopper", "counter-hopper-substrate",
                    "hopper-entry-gate-fixture", "hopper-runtime-gate-fixture"):
        subprocess.run([cargo, "rustc", "--locked", "--release", "-p", package, "--target",
                        TARGET, "--lib", "--", "-C", "link-arg=--emit-relocs", "-C", "save-temps"],
                       cwd=ROOT, env=env, check=True)
        name = package.replace("-", "_") + ".so"
        shutil.copyfile(args.target / TARGET / "release" / name, args.out / ("relink-" + name))


if __name__ == "__main__":
    main()
