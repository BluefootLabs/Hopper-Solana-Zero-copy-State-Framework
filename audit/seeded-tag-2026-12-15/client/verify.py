"""Run the generated decoder for a fixed account with one u8 field."""
import os
from pathlib import Path
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


def main():
    with tempfile.TemporaryDirectory() as scratch:
        work = Path(scratch)
        lib = work / "debug"
        binary = work / ("generate.exe" if os.name == "nt" else "generate")
        subprocess.run([
            "cargo", "+1.99.1", "build", "--locked", "-p", "hopper-schema",
            "--target-dir", str(work),
        ], cwd=ROOT, check=True)
        subprocess.run([
            "rustc", "+1.99.1", "--edition=2021", str(HERE / "generate.rs"),
            "-L", f"dependency={lib / 'deps'}", "--extern",
            f"hopper_schema={lib / 'libhopper_schema.rlib'}", "-o", str(binary),
        ], cwd=work, check=True)
        source = subprocess.check_output([str(binary)], cwd=work, text=True)
        # The u8 decoder has no public keys. Drop the unused web3 import.
        assert source.count("PublicKey") == 1
        source = source.replace('import { PublicKey } from "@solana/web3.js";', "")
        (work / "accounts.mts").write_text(source, encoding="utf8")
        (work / "exercise.mts").write_bytes((HERE / "exercise.mts").read_bytes())
        subprocess.run(["node", "--experimental-strip-types", "exercise.mts"], cwd=work, check=True)


if __name__ == "__main__":
    main()
