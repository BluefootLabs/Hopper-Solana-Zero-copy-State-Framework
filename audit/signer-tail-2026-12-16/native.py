"""Run the direct and scanner proofs in smaller, independent Kani links."""
import argparse
from pathlib import Path
import re
import runpy
import subprocess

HERE = Path(__file__).resolve().parent
COPY = runpy.run_path(str(HERE.parent / "layout-lock-2026-12-16/replay.py"))["copy_sources"]


def main(out):
    source = out / "sources"
    COPY(source)
    root = source / "crates/hopper-native/src"
    proofs = root / "raw_input/kani_proofs"
    raw = root / "raw_input.rs"
    rent = root / "sysvar.rs"
    scanner = proofs / "differential_scan_frame_two_accounts.rs"
    files = [raw, rent, *proofs.glob("*.rs")]
    original = {p: p.read_text(encoding="utf-8") for p in files}

    def select(path, group):
        def include(match):
            # Keep the proof body, bounds and solver. Exclude unrelated entry points.
            direct = path == rent or (path == raw and len(match[1]) == 4)
            keep = direct if group == "direct" else path == scanner
            return match[0] if keep else match[1] + "#[cfg(any())]\n#[kani::proof]"
        return re.sub(r"^( *)#\[kani::proof\]", include, original[path], flags=re.M)

    for group, count in [("direct", 22), ("scanner", 91)]:
        for path in files:
            path.write_text(select(path, group), encoding="utf-8")
        log = out / (group + ".log")
        with log.open("w", encoding="utf-8") as output:
            subprocess.run(["cargo", "kani", "-p", "hopper-native", "--jobs", "2",
                            "--output-format", "terse"], cwd=source, stdout=output,
                           stderr=subprocess.STDOUT, check=True)
        text = log.read_text(encoding="utf-8")
        expected = f"Complete - {count} successfully verified harnesses, 0 failures, {count} total"
        if expected not in text:
            raise SystemExit(f"Incomplete batch, inspect {log}")
        print(group, expected, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="fresh scratch directory")
    main(parser.parse_args().out.resolve())
