"""Replay create_proposal on the two measured treasury executables."""

import argparse
from collections import Counter
import json
import os
from pathlib import Path
import runpy
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
for name in ("observer", "control_grid", "candidate_grid", "scratch", "output"):
    parser.add_argument(name, type=Path)
args = parser.parse_args()
study = Path(__file__).resolve().parents[1]
trace_tools = runpy.run_path(str(study / "trace-gaps.py"))
digest = trace_tools["digest"]
expected_observer = json.loads((study / "instruction-traces.json").read_bytes())["observerSha256"]
assert digest(args.observer) == expected_observer

results = {}
for name, grid in (("control", args.control_grid), ("candidate", args.candidate_grid)):
    rows = json.loads((grid / "flows.json").read_bytes())
    row = next(r for r in rows if r["case"] == "treasury" and r["framework"] == "hopper")
    image = grid / "grid/treasury/hopper/treasury_hopper.so"
    assert digest(image) == row["sha256"]
    folder = (args.scratch / name).resolve()
    folder.mkdir(parents=True, exist_ok=False)
    cmd = [args.observer.resolve(), "--so", image.resolve(), *row["args"]]
    replay = subprocess.run(cmd, check=True, text=True, capture_output=True,
                            env=dict(os.environ, SBF_TRACE_DIR=str(folder), SBF_TRACE_DISASSEMBLE="1"))
    instructions = json.loads(replay.stdout)["instructions"]
    assert [(r["name"], r["compute_units"], r["ok"]) for r in instructions] == [
        (r["name"], r["compute_units"], True) for r in row["instructions"]
    ]
    cu = next(r["compute_units"] for r in instructions if r["name"] == "create_proposal")
    matches = [path for path in folder.iterdir() if path.is_dir()
               and int((path / "meter.txt").read_text()) == cu
               and (path / "instruction.bin").read_bytes() == bytes.fromhex("0790d0030000000000fe")]
    assert len(matches) == 1, matches
    selected = matches[0]
    pid = row["args"][row["args"].index("--program-id") + 1]
    results[name] = dict(elfSha256=row["sha256"], computeUnits=cu,
                         instructionHex=(selected / "instruction.bin").read_bytes().hex(),
                         **trace_tools["one_trace"](selected, row["sha256"], pid))

assert results["control"]["instructionHex"] == results["candidate"]["instructionHex"]
delta = Counter(results["candidate"]["mnemonics"])
delta.subtract(results["control"]["mnemonics"])
report = dict(observerSha256=expected_observer, mollusk="0.14.0", instruction="create_proposal",
              mnemonicDelta={key: value for key, value in sorted(delta.items()) if value},
              **results)
args.output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")
print("Root instructions", *(results[n]["steps"] for n in ("control", "candidate")))
print("Executed instruction changes", report["mnemonicDelta"])
