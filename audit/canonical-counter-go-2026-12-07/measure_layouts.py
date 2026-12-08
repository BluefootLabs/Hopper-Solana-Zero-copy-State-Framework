"""Replay the canonical sweep and compare the cost of storing or hashing seeds."""

import argparse
import json
from pathlib import Path
import runpy


def main():
    folder = Path(__file__).resolve().parent
    root = folder.parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--verifier", type=Path, required=True)
    parser.add_argument("--canonical-elf", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    bench = runpy.run_path(str(root / "scripts/bench-framework-comparison.py"))
    fixtures = {r["directory"]: r for r in bench["HOPPER_FIXTURES"]["counter"] if r.get("arch") == "v3"}
    archived = root / "bench/framework-comparison/results/sbf/v3"
    rows = []
    for pair in json.loads((folder / "bump-sweep.json").read_text(encoding="utf-8")):
        bench["PROGRAM_IDS"]["counter"] = pair["program"]
        row = {"program": pair["program"], "bump": pair["bump"]}
        for key, fixture, elf in (
            ("hashed", "hopper", archived / "counter_hopper.so"),
            ("storedAny", "hopper-seeded-any", archived / "counter_hopper_seeded_any.so"),
            ("storedCanonicalBefore", "hopper-seeded", archived / "counter_hopper_seeded.so"),
            ("storedCanonical", "hopper-seeded", args.canonical_elf),
        ):
            result = bench["measure"](args.verifier.resolve(), "counter", elf.resolve(), fixtures[fixture])
            row[key] = {name: result[name] for name in ("initialize", "increment", "account_size", "bytes", "elf_sha256")}
        for key, recorded in (("storedCanonicalBefore", "before"), ("storedCanonical", "after")):
            assert all(row[key][name] == value for name, value in pair[recorded].items()), pair["program"]
        rows.append(row)
    args.out.write_text(json.dumps(rows, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
