"""Replay Hopper's sBPF v3 variants with the same deployment flags as the peer grid."""
import argparse
import hashlib
import json
from pathlib import Path
import runpy
import subprocess


HERE = Path(__file__).resolve().parent


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("cli", "verifier", "release", "output"):
        parser.add_argument("--" + key, type=Path, required=True)
    args = parser.parse_args()
    opts = runpy.run_path(str(HERE.parents[1] / "scripts/bench-framework-comparison.py"))
    report = json.loads((args.release / "results.json").read_bytes())
    output = []
    for case, configs in opts["HOPPER_FIXTURES"].items():
        for i, cfg in enumerate(configs):
            if cfg.get("arch") != "v3":
                continue
            [original] = [r for r in report[case] if r["label"] == cfg["label"] and r["source"] == "measured here"]
            source = opts["artifact_dir"](args.release / "sbf", cfg) / (cfg["crate"] + ".so")
            assert digest(source) == original["elf_sha256"]
            row = dict(case=case, original=original)
            for mode, flags in (("packed", []), ("folded", ["--fold-returns"])):
                dest = args.output / mode / case / str(i) / source.name
                dest.parent.mkdir(parents=True, exist_ok=True)
                subprocess.run([args.cli, "pack", "--compact-headers", *flags, source, dest],
                               capture_output=True, check=True)
                row[mode] = opts["measure"](args.verifier, case, dest, cfg)
            for key in (["hello"] if case == "hello" else ["initialize", "increment"]):
                assert row["folded"][key] <= row["packed"][key] == original[key]
            assert row["folded"]["bytes"] == row["packed"]["bytes"] <= original["bytes"]
            if case == "counter":
                for key in ["account_size", "minimum_lamports"]:
                    assert row["folded"][key] == row["packed"][key] == original[key]
            output.append(row)
    receipt = dict(cliSha256=digest(args.cli), verifierSha256=digest(args.verifier), rows=output)
    (args.output / "variants.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf8")
    print(len(output), "variant pairs")


if __name__ == "__main__":
    main()
